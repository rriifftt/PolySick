use std::sync::atomic::Ordering;

use crate::engine::prng::Xoshiro128PlusPlus;
use crate::engine::transport::{FixedEventBuffer, LaneParamsSnapshot, MidiOutEvent};
use crate::state::{
    CcCurve, CcStepMode, SharedSequencerState, UiFeedbackState, CC_SMOOTH_INTERVAL_SAMPLES,
};

/// Independent polymetric MIDI CC modulator runtime per lane
#[derive(Clone, Copy, Debug)]
pub struct CcModRuntime {
    lane_idx: usize,
    prng: Xoshiro128PlusPlus,
    current_val: f32,
    next_val: f32,
    current_curve: CcCurve,
    last_sent_val: Option<f32>,
    last_step_index: Option<u64>,
    samples_since_smooth_emit: u32,
}

impl CcModRuntime {
    pub fn new(lane_idx: usize) -> Self {
        Self {
            lane_idx,
            prng: Xoshiro128PlusPlus::from_seed(0xCC00_0000_0000_0001u64 ^ ((lane_idx as u64 + 1) * 0x517C_C1B7)),
            current_val: 0.5,
            next_val: 0.5,
            current_curve: CcCurve::Step,
            last_sent_val: None,
            last_step_index: None,
            samples_since_smooth_emit: CC_SMOOTH_INTERVAL_SAMPLES,
        }
    }

    pub fn reset(&mut self) {
        self.last_sent_val = None;
        self.last_step_index = None;
        self.samples_since_smooth_emit = CC_SMOOTH_INTERVAL_SAMPLES;
    }

    #[inline]
    fn sample_step_value(&mut self, matrix: &SharedSequencerState, step: usize) -> (Option<f32>, CcCurve) {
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
        (val, data.curve)
    }

    pub fn process_block(
        &mut self,
        lp: &LaneParamsSnapshot,
        audible: bool,
        matrix: &SharedSequencerState,
        feedback: &UiFeedbackState,
        block_start_beat: f64,
        delta_b: f64,
        num_samples: usize,
        sync_reset_beats: Option<f64>,
        out: &mut FixedEventBuffer,
    ) {
        if !lp.cc_enabled || !audible || num_samples == 0 || delta_b <= 0.0 {
            feedback.active_cc_step[self.lane_idx].store(255, Ordering::Relaxed);
            return;
        }

        let (s_min, _, win_len) = lp.normalized_cc_window();
        let step_beats = lp.cc_clock_div.step_beats();
        let mut s = 0usize;

        while s < num_samples {
            let beat = block_start_beat + (s as f64) * delta_b;
            let local_beat = match sync_reset_beats {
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

                let (sampled, curve) = self.sample_step_value(matrix, step_idx);
                if let Some(v) = sampled {
                    self.current_val = v;
                }
                self.current_curve = curve;

                // Look ahead to next step target for smooth interpolation
                let next_data = matrix.load_cc_step(self.lane_idx, next_step_idx);
                self.next_val = match next_data.mode {
                    CcStepMode::Hold => self.current_val,
                    CcStepMode::Fixed => (next_data.value.min(127) as f32) / 127.0,
                    CcStepMode::SampleAndHold => {
                        let offset = self.prng.signed_range(next_data.rand_depth);
                        (next_data.value as i32 + offset).clamp(0, 127) as f32 / 127.0
                    }
                };

                self.emit_if_changed(s as u32, lp.midi_channel, lp.cc_number, self.current_val, feedback, out);
                self.samples_since_smooth_emit = 0;
            } else if self.current_curve != CcCurve::Step {
                self.samples_since_smooth_emit = self.samples_since_smooth_emit.saturating_add(1);
                if self.samples_since_smooth_emit >= CC_SMOOTH_INTERVAL_SAMPLES {
                    self.samples_since_smooth_emit = 0;
                    let interp = match self.current_curve {
                        CcCurve::Step => self.current_val,
                        CcCurve::Linear => self.current_val + (self.next_val - self.current_val) * phase,
                        CcCurve::SmoothCosine => {
                            let t = 0.5 * (1.0 - (std::f32::consts::PI * phase).cos());
                            self.current_val + (self.next_val - self.current_val) * t
                        }
                    };
                    self.emit_if_changed(s as u32, lp.midi_channel, lp.cc_number, interp, feedback, out);
                }
            }

            // Advance by 1 sample if smooth or near a step boundary; otherwise jump to next boundary
            let samples_to_next_step = (((pulse_idx + 1) as f64 * step_beats - local_beat) / delta_b)
                .ceil()
                .max(1.0) as usize;
            if self.current_curve == CcCurve::Step {
                s = s.saturating_add(samples_to_next_step);
            } else {
                let stride = (CC_SMOOTH_INTERVAL_SAMPLES as usize)
                    .min(samples_to_next_step)
                    .max(1);
                s = s.saturating_add(stride);
            }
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
