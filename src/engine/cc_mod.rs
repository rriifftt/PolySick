use std::sync::atomic::Ordering;

use crate::engine::prng::Xoshiro128PlusPlus;
use crate::engine::transport::{BlockTiming, FixedEventBuffer, LaneParamsSnapshot, MidiOutEvent};
use crate::state::{
    CcCurve, CcStepMode, SharedSequencerState, UiFeedbackState, CC_SMOOTH_INTERVAL_SAMPLES,
    NO_ACTIVE_STEP,
};

/// Independent polymetric MIDI CC modulator runtime per lane
#[derive(Clone, Copy, Debug)]
pub struct CcModRuntime {
    lane_idx: usize,
    prng: Xoshiro128PlusPlus,
    current_val: f32,
    next_val: f32,
    current_curve: CcCurve,
    /// Pre-sampled S&H target for the upcoming pulse so smooth interpolation lands without jumping
    pending_sh_next: Option<(u64, f32)>,
    last_sent_val: Option<f32>,
    last_step_index: Option<u64>,
    samples_since_smooth_emit: u32,
}

impl CcModRuntime {
    pub fn new(lane_idx: usize) -> Self {
        Self {
            lane_idx,
            prng: Xoshiro128PlusPlus::from_seed(
                0xCC00_0000_0000_0001u64 ^ ((lane_idx as u64 + 1) * 0x517C_C1B7),
            ),
            current_val: 0.5,
            next_val: 0.5,
            current_curve: CcCurve::Step,
            pending_sh_next: None,
            last_sent_val: None,
            last_step_index: None,
            samples_since_smooth_emit: CC_SMOOTH_INTERVAL_SAMPLES,
        }
    }

    pub fn reset(&mut self) {
        self.pending_sh_next = None;
        self.last_sent_val = None;
        self.last_step_index = None;
        self.samples_since_smooth_emit = CC_SMOOTH_INTERVAL_SAMPLES;
    }

    #[inline]
    fn sample_step_value(
        &mut self,
        matrix: &SharedSequencerState,
        step: usize,
    ) -> (Option<f32>, CcStepMode, CcCurve) {
        let data = matrix.load_cc_step(self.lane_idx, step);
        let val = match data.mode {
            CcStepMode::Hold => None,
            CcStepMode::Fixed => Some((data.value.min(127) as f32) / 127.0),
            CcStepMode::SampleAndHold => {
                let offset = self.prng.signed_range(data.rand_depth);
                let v = (data.value as i32 + offset).clamp(0, 127) as f32 / 127.0;
                Some(v)
            }
        };
        (val, data.mode, data.curve)
    }

    pub fn process_block(
        &mut self,
        lp: &LaneParamsSnapshot,
        audible: bool,
        matrix: &SharedSequencerState,
        feedback: &UiFeedbackState,
        timing: BlockTiming,
        out: &mut FixedEventBuffer,
    ) {
        if !lp.cc_enabled || !audible || timing.num_samples == 0 || timing.delta_b <= 0.0 {
            feedback.active_cc_step[self.lane_idx].store(NO_ACTIVE_STEP, Ordering::Relaxed);
            return;
        }

        let block_end_beat = timing.block_start_beat + (timing.num_samples as f64) * timing.delta_b;
        if block_end_beat <= 0.0 {
            return;
        }

        let (s_min, _, win_len) = lp.normalized_cc_window();
        let step_beats = lp.cc_clock_div.step_beats();
        let mut s = if timing.block_start_beat < 0.0 {
            ((-timing.block_start_beat) / timing.delta_b)
                .ceil()
                .max(0.0) as usize
        } else {
            0
        };

        while s < timing.num_samples {
            let beat = timing.block_start_beat + (s as f64) * timing.delta_b;
            let local_beat = match timing.sync_reset_beats {
                Some(rb) if rb > 0.0 => beat.rem_euclid(rb),
                _ => beat.max(0.0),
            };

            let pulse_f = local_beat / step_beats;
            let pulse_idx = pulse_f.floor().max(0.0) as u64;
            let phase = (pulse_f - pulse_f.floor()).clamp(0.0, 1.0) as f32;
            let step_idx = s_min + ((pulse_idx as usize) % win_len);
            let next_step_idx = s_min + (((pulse_idx as usize) + 1) % win_len);

            let stepped = self.last_step_index != Some(pulse_idx);
            if stepped {
                self.last_step_index = Some(pulse_idx);
                feedback.active_cc_step[self.lane_idx].store(step_idx as u8, Ordering::Relaxed);

                let cur_data = matrix.load_cc_step(self.lane_idx, step_idx);
                let reused_sh = match self.pending_sh_next.take() {
                    Some((target_pulse, v))
                        if target_pulse == pulse_idx
                            && cur_data.mode == CcStepMode::SampleAndHold =>
                    {
                        Some(v)
                    }
                    _ => None,
                };

                if let Some(v) = reused_sh {
                    self.current_val = v;
                    self.current_curve = cur_data.curve;
                } else {
                    let (sampled, _, curve) = self.sample_step_value(matrix, step_idx);
                    if let Some(v) = sampled {
                        self.current_val = v;
                    }
                    self.current_curve = curve;
                }

                // Look ahead to next step target only when smooth interpolation is active
                if self.current_curve != CcCurve::Step {
                    let (next_sampled, next_mode, _) =
                        self.sample_step_value(matrix, next_step_idx);
                    self.next_val = next_sampled.unwrap_or(self.current_val);
                    if next_mode == CcStepMode::SampleAndHold {
                        self.pending_sh_next = Some((pulse_idx + 1, self.next_val));
                    }
                } else {
                    self.next_val = self.current_val;
                }

                self.emit_if_changed(
                    s as u32,
                    lp.midi_channel,
                    lp.cc_number,
                    self.current_val,
                    feedback,
                    out,
                );
                self.samples_since_smooth_emit = 0;
            } else if self.current_curve != CcCurve::Step
                && self.samples_since_smooth_emit >= CC_SMOOTH_INTERVAL_SAMPLES
            {
                self.samples_since_smooth_emit = 0;
                let interp = match self.current_curve {
                    CcCurve::Step => self.current_val,
                    CcCurve::Linear => {
                        self.current_val + (self.next_val - self.current_val) * phase
                    }
                    CcCurve::SmoothCosine => {
                        let t = 0.5 * (1.0 - (std::f32::consts::PI * phase).cos());
                        self.current_val + (self.next_val - self.current_val) * t
                    }
                };
                self.emit_if_changed(
                    s as u32,
                    lp.midi_channel,
                    lp.cc_number,
                    interp,
                    feedback,
                    out,
                );
            }

            let next_pulse_beat = (pulse_idx + 1) as f64 * step_beats;
            let next_boundary_beat = match timing.sync_reset_beats {
                Some(rb) if rb > 0.0 => next_pulse_beat.min(rb),
                _ => next_pulse_beat,
            };
            let samples_to_next_step = ((next_boundary_beat - local_beat) / timing.delta_b)
                .ceil()
                .max(1.0) as usize;

            let stride = if self.current_curve == CcCurve::Step {
                samples_to_next_step
            } else {
                let rem_to_smooth = CC_SMOOTH_INTERVAL_SAMPLES
                    .saturating_sub(self.samples_since_smooth_emit)
                    .max(1) as usize;
                rem_to_smooth.min(samples_to_next_step).max(1)
            };

            let advance = stride.min(timing.num_samples - s);
            s += advance;
            self.samples_since_smooth_emit =
                self.samples_since_smooth_emit.saturating_add(advance as u32);
        }
    }

    #[inline]
    fn emit_if_changed(
        &mut self,
        timing: u32,
        channel: u8,
        cc: u8,
        value: f32,
        feedback: &UiFeedbackState,
        out: &mut FixedEventBuffer,
    ) {
        let clamped = value.clamp(0.0, 1.0);
        let should_emit = match self.last_sent_val {
            None => true,
            Some(prev) => (clamped - prev).abs() >= (1.0 / 256.0),
        };
        if should_emit {
            self.last_sent_val = Some(clamped);
            feedback.last_cc_value[self.lane_idx]
                .store((clamped * 127.0).round() as u8, Ordering::Relaxed);
            out.push(MidiOutEvent::MidiCC {
                timing,
                channel,
                cc,
                value: clamped,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::CcStepData;

    fn run_cc_sim(
        matrix: &SharedSequencerState,
        lp: &LaneParamsSnapshot,
        total_samples: usize,
        block_size: usize,
    ) -> Vec<(u64, f32)> {
        let mut cc = CcModRuntime::new(0);
        let feedback = UiFeedbackState::default();
        let mut buf = FixedEventBuffer::new();
        let sr = 48_000.0_f64;
        let bpm = 120.0_f64;
        let delta_b = bpm / (60.0 * sr);
        let mut recorded = Vec::new();

        let mut pos = 0usize;
        while pos < total_samples {
            let n = block_size.min(total_samples - pos);
            buf.clear();
            let timing = BlockTiming {
                block_start_beat: pos as f64 * delta_b,
                delta_b,
                num_samples: n,
                beats_per_bar: 4.0,
                sync_reset_beats: None,
                block_start_abs: pos as u64,
                reset_phase: pos == 0,
            };
            cc.process_block(lp, true, matrix, &feedback, timing, &mut buf);
            for &ev in buf.as_slice() {
                if let MidiOutEvent::MidiCC { timing, value, .. } = ev {
                    recorded.push((pos as u64 + timing as u64, value));
                }
            }
            pos += n;
        }
        recorded
    }

    #[test]
    fn smooth_cc_emits_at_64_sample_intervals_and_is_block_size_invariant() {
        let matrix = SharedSequencerState::empty();
        matrix.store_cc_step(
            0,
            0,
            CcStepData {
                mode: CcStepMode::Fixed,
                value: 0,
                rand_depth: 0,
                curve: CcCurve::Linear,
            },
        );
        matrix.store_cc_step(
            0,
            1,
            CcStepData {
                mode: CcStepMode::Fixed,
                value: 127,
                rand_depth: 0,
                curve: CcCurve::Step,
            },
        );

        let lp = LaneParamsSnapshot {
            cc_enabled: true,
            cc_start_step: 0,
            cc_end_step: 1,
            ..Default::default()
        };

        // 1 step at 120 BPM, 48kHz, x1 (0.25 beat) = 6000 samples
        let evs_64 = run_cc_sim(&matrix, &lp, 6000, 64);
        let evs_100 = run_cc_sim(&matrix, &lp, 6000, 100);
        let evs_257 = run_cc_sim(&matrix, &lp, 6000, 257);

        // Must emit ~93 smooth points (every 64 samples), NOT 1-2 points!
        assert!(evs_64.len() > 80, "expected dense smooth updates, got {}", evs_64.len());
        assert_eq!(evs_64[0].0, 0);
        assert_eq!(evs_64[1].0, CC_SMOOTH_INTERVAL_SAMPLES as u64);
        assert_eq!(evs_64[2].0, (CC_SMOOTH_INTERVAL_SAMPLES * 2) as u64);

        // Identical timestamps and values regardless of audio buffer size
        assert_eq!(evs_64, evs_100, "block size 64 vs 100 mismatch");
        assert_eq!(evs_64, evs_257, "block size 64 vs 257 mismatch");
    }

    #[test]
    fn smooth_sample_and_hold_lands_continuously_on_target() {
        let matrix = SharedSequencerState::empty();
        matrix.store_cc_step(
            0,
            0,
            CcStepData {
                mode: CcStepMode::Fixed,
                value: 10,
                rand_depth: 0,
                curve: CcCurve::Linear,
            },
        );
        matrix.store_cc_step(
            0,
            1,
            CcStepData {
                mode: CcStepMode::SampleAndHold,
                value: 96,
                rand_depth: 30,
                curve: CcCurve::Step,
            },
        );

        let lp = LaneParamsSnapshot {
            cc_enabled: true,
            cc_start_step: 0,
            cc_end_step: 1,
            ..Default::default()
        };

        // Run slightly past step 1 boundary (6000 samples)
        let evs = run_cc_sim(&matrix, &lp, 6200, 128);
        let before_boundary = evs.iter().rev().find(|&&(t, _)| t < 6000).unwrap();
        let at_boundary = evs.iter().find(|&&(t, _)| t >= 6000).unwrap();

        // Linear ramp must approach the exact landed S&H value smoothly (no sudden jump > 0.05)
        assert!(
            (at_boundary.1 - before_boundary.1).abs() < 0.05,
            "discontinuity at S&H boundary: before={} at={}",
            before_boundary.1,
            at_boundary.1
        );
    }
}
