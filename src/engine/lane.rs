use std::sync::atomic::Ordering;

use crate::engine::cc_mod::CcModRuntime;
use crate::engine::inter_lane::{LaneBlockCandidates, TriggerCandidate};
use crate::engine::prng::Xoshiro128PlusPlus;
use crate::engine::scale::compute_midi_note;
use crate::engine::transport::{EngineParamsSnapshot, FixedEventBuffer, LaneParamsSnapshot};
use crate::engine::voice::{LaneVoiceManager, PendingRatchet};
use crate::params::PlayDirection;
use crate::state::{SharedSequencerState, StepData, StepState, TrigCondition, UiFeedbackState};

pub struct LaneRuntime {
    pub lane_idx: usize,
    pub voice: LaneVoiceManager,
    pub cc_mod: CcModRuntime,
    pub prng: Xoshiro128PlusPlus,
    /// Stateful step position for Brownian walk
    pub brownian_pos: usize,
    /// Whether the previous step on this lane fired (for Prev / !Prev condition)
    pub prev_step_fired: bool,
    /// Previous audibility state (for detecting Mute/Solo transition to flush active notes)
    pub was_audible: bool,
    /// Previous MIDI channel (for flushing active note if channel changes mid-note)
    pub prev_channel: u8,
    /// Last fired (cycle_idx, grid_pulse) to guarantee zero double-fires across buffer boundaries
    pub last_fired_key: Option<(u64, u64)>,
    /// Free-mode polymetric sequence step counter (survives DAW loop wraparound)
    pub free_seq_counter: u64,
    /// Free-mode grid origin beat (re-anchored on PPQ jump so hits stay locked to DAW grid)
    pub free_grid_origin: f64,
    /// Free-mode next grid pulse index
    pub free_next_grid_pulse: u64,
    /// Previous step duration in beats (to re-anchor Free grid smoothly when ClockDiv / Polyrhythm changes)
    pub prev_step_beats: f64,
    /// Last absolute sample where this lane fired a NoteOn (for Inter-Lane coincidence)
    pub last_fire_sample_abs: Option<u64>,
}

impl LaneRuntime {
    pub fn new(lane_idx: usize) -> Self {
        Self {
            lane_idx,
            voice: LaneVoiceManager::default(),
            cc_mod: CcModRuntime::new(lane_idx),
            prng: Xoshiro128PlusPlus::from_seed(
                0xA5A5_1234_5678_9ABCu64
                    ^ (lane_idx as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15),
            ),
            brownian_pos: 0,
            prev_step_fired: false,
            was_audible: true,
            prev_channel: 0,
            last_fired_key: None,
            free_seq_counter: 0,
            free_grid_origin: 0.0,
            free_next_grid_pulse: 0,
            prev_step_beats: 0.25,
            last_fire_sample_abs: None,
        }
    }

    pub fn on_transport_stop(&mut self, out: &mut FixedEventBuffer) {
        self.voice.flush_all(0, out);
        self.cc_mod.reset();
        self.last_fired_key = None;
        self.last_fire_sample_abs = None;
    }

    pub fn on_transport_start(
        &mut self,
        lp: &LaneParamsSnapshot,
        start_beat: f64,
        beats_per_bar: f64,
        sync_reset_beats: Option<f64>,
    ) {
        let (s_min, _, _) = lp.normalized_window();
        self.brownian_pos = s_min;
        self.prev_step_fired = false;
        self.last_fired_key = None;
        self.last_fire_sample_abs = None;
        self.cc_mod.reset();

        let step_beats = lp.step_beats(beats_per_bar);
        self.prev_step_beats = step_beats;
        if sync_reset_beats.is_none() {
            // Anchor Free mode cleanly to DAW timeline at transport start
            self.free_grid_origin = 0.0;
            let p_est = ((start_beat - lp.micro_shift * step_beats) / step_beats)
                .floor()
                .max(0.0) as u64;
            let mut p = p_est;
            // Walk forward if p is already strictly before start_beat (except p==0 with negative shift at beat 0)
            while p < p_est + 4 {
                let t = pulse_beat(0.0, p, step_beats, lp.swing, lp.micro_shift);
                if t >= start_beat - 1e-9 || (p == 0 && start_beat <= 1e-6 && lp.micro_shift < 0.0) {
                    break;
                }
                p += 1;
            }
            self.free_next_grid_pulse = p;
            self.free_seq_counter = p;
        }
    }

    /// Handles DAW Loop Wraparound / Seek PPQ Jump while playing == true
    pub fn on_ppq_jump(
        &mut self,
        lp: &LaneParamsSnapshot,
        new_beat: f64,
        beats_per_bar: f64,
        sync_reset_beats: Option<f64>,
        out: &mut FixedEventBuffer,
    ) {
        // 1. Immediately terminate any sounding/tied note & clear pending ratchets
        self.voice.flush_all(0, out);
        self.last_fire_sample_abs = None;
        self.cc_mod.reset();
        self.last_fired_key = None;

        let (s_min, _, _) = lp.normalized_window();
        let _ = beats_per_bar;

        if sync_reset_beats.is_some() {
            // SyncReset mode: reset Brownian walker to start on jump
            self.brownian_pos = s_min;
        } else {
            // Free mode: preserve `free_seq_counter` so polymeter keeps evolving across DAW loop,
            // while re-anchoring grid origin to `new_beat` so hits lock tightly to DAW beats!
            self.free_grid_origin = new_beat;
            self.free_next_grid_pulse = 0;
        }
    }

    #[inline]
    fn compute_step_for_pulse(
        &mut self,
        lp: &LaneParamsSnapshot,
        seq_pulse: u64,
    ) -> (usize, u64) {
        let (s_min, s_max, len) = lp.normalized_window();
        if len <= 1 {
            return (s_min, seq_pulse);
        }
        let l = len as u64;
        match lp.direction {
            PlayDirection::Forward => {
                let idx = s_min + (seq_pulse % l) as usize;
                (idx, seq_pulse / l)
            }
            PlayDirection::Reverse => {
                let idx = s_max - (seq_pulse % l) as usize;
                (idx, seq_pulse / l)
            }
            PlayDirection::Pendulum => {
                let period = 2 * l - 2;
                let k = seq_pulse % period;
                let idx = if k < l {
                    s_min + k as usize
                } else {
                    s_max - (k - l + 1) as usize
                };
                (idx, seq_pulse / period)
            }
            PlayDirection::PendulumRepeat => {
                let period = 2 * l;
                let k = seq_pulse % period;
                let idx = if k < l {
                    s_min + k as usize
                } else {
                    s_max - (k - l) as usize
                };
                (idx, seq_pulse / period)
            }
            PlayDirection::Random => {
                let idx = s_min + self.prng.next_bounded(len);
                (idx, seq_pulse / l)
            }
            PlayDirection::Brownian => {
                if self.brownian_pos < s_min || self.brownian_pos > s_max {
                    self.brownian_pos = s_min;
                }
                let current = self.brownian_pos;
                let delta: isize = if self.prng.next_bool() { 1 } else { -1 };
                let rel = (current - s_min) as isize + delta;
                let next_rel = rel.rem_euclid(len as isize) as usize;
                self.brownian_pos = s_min + next_rel;
                (current, seq_pulse / l)
            }
        }
    }

    /// Deterministic lookahead for TIE hold extension (returns true if next step is TIE)
    #[inline]
    fn peek_next_step_is_tie(
        &self,
        lp: &LaneParamsSnapshot,
        next_seq_pulse: u64,
        matrix: &SharedSequencerState,
    ) -> bool {
        let (s_min, s_max, len) = lp.normalized_window();
        if len <= 1 {
            return matrix.load_step(self.lane_idx, s_min).state == StepState::Tie;
        }
        let l = len as u64;
        let next_idx = match lp.direction {
            PlayDirection::Forward => Some(s_min + (next_seq_pulse % l) as usize),
            PlayDirection::Reverse => Some(s_max - (next_seq_pulse % l) as usize),
            PlayDirection::Pendulum => {
                let period = 2 * l - 2;
                let k = next_seq_pulse % period;
                Some(if k < l {
                    s_min + k as usize
                } else {
                    s_max - (k - l + 1) as usize
                })
            }
            PlayDirection::PendulumRepeat => {
                let period = 2 * l;
                let k = next_seq_pulse % period;
                Some(if k < l {
                    s_min + k as usize
                } else {
                    s_max - (k - l) as usize
                })
            }
            PlayDirection::Random | PlayDirection::Brownian => None,
        };
        if let Some(idx) = next_idx {
            matrix.load_step(self.lane_idx, idx).state == StepState::Tie
        } else {
            false
        }
    }

    #[inline]
    fn evaluate_condition(
        &mut self,
        step: StepData,
        loop_iter: u64,
        global_fill: bool,
    ) -> bool {
        match step.trig_cond {
            TrigCondition::Probability => self.prng.chance_pct(step.probability),
            TrigCondition::First => loop_iter == 0,
            TrigCondition::NotFirst => loop_iter > 0,
            TrigCondition::Fill => global_fill,
            TrigCondition::NotFill => !global_fill,
            TrigCondition::Prev => self.prev_step_fired,
            TrigCondition::NotPrev => !self.prev_step_fired,
            TrigCondition::Ratio1_2 => (loop_iter % 2) == 0,
            TrigCondition::Ratio2_2 => (loop_iter % 2) == 1,
            TrigCondition::Ratio1_3 => (loop_iter % 3) == 0,
            TrigCondition::Ratio2_3 => (loop_iter % 3) == 1,
            TrigCondition::Ratio3_3 => (loop_iter % 3) == 2,
            TrigCondition::Ratio1_4 => (loop_iter % 4) == 0,
            TrigCondition::Ratio2_4 => (loop_iter % 4) == 1,
            TrigCondition::Ratio3_4 => (loop_iter % 4) == 2,
            TrigCondition::Ratio4_4 => (loop_iter % 4) == 3,
            TrigCondition::Ratio1_8 => (loop_iter % 8) == 0,
            TrigCondition::Ratio2_8 => (loop_iter % 8) == 1,
            TrigCondition::Ratio4_8 => (loop_iter % 8) == 3,
            TrigCondition::Ratio8_8 => (loop_iter % 8) == 7,
        }
    }

    /// Pass 1: Collects all step trigger candidates for this lane inside [block_start_beat, block_end_beat)
    pub fn collect_block_candidates(
        &mut self,
        params: &EngineParamsSnapshot,
        matrix: &SharedSequencerState,
        feedback: &UiFeedbackState,
        block_start_beat: f64,
        delta_b: f64,
        num_samples: usize,
        beats_per_bar: f64,
        just_started: bool,
        out_flush: &mut FixedEventBuffer,
        candidates: &mut LaneBlockCandidates,
    ) {
        candidates.clear();
        let lp = &params.lanes[self.lane_idx];
        let audible = params.lane_audible(self.lane_idx);

        // Anti-hanging-note: flush immediately if lane transitioned to muted/non-soloed or MIDI Ch changed
        if (self.was_audible && !audible) || (self.prev_channel != lp.midi_channel) {
            self.voice.flush_all(0, out_flush);
        }
        self.was_audible = audible;
        self.prev_channel = lp.midi_channel;

        if num_samples == 0 || delta_b <= 0.0 {
            return;
        }

        let step_beats = lp.step_beats(beats_per_bar);
        let block_end_beat = block_start_beat + (num_samples as f64) * delta_b;

        // Re-anchor grid phase smoothly if step_beats changed mid-playback (e.g. ClockDiv x1 -> /4)
        if !just_started && (step_beats - self.prev_step_beats).abs() > 1e-9 {
            self.last_fired_key = None;
            if params.sync_reset.bars().is_none() {
                if block_start_beat < self.free_grid_origin {
                    self.free_grid_origin = block_start_beat;
                    self.free_next_grid_pulse = 0;
                } else {
                    let rel = block_start_beat - self.free_grid_origin;
                    let mut p = ((rel - lp.micro_shift * step_beats) / step_beats)
                        .floor()
                        .max(0.0) as u64;
                    let p_limit = p.saturating_add(4);
                    while p < p_limit {
                        let t = pulse_beat(
                            self.free_grid_origin,
                            p,
                            step_beats,
                            lp.swing,
                            lp.micro_shift,
                        );
                        if t >= block_start_beat - 1e-9 {
                            break;
                        }
                        p += 1;
                    }
                    self.free_next_grid_pulse = p;
                }
            }
        }
        self.prev_step_beats = step_beats;

        if let Some(bars) = params.sync_reset.bars() {
            let reset_beats = bars * beats_per_bar;
            let min_cycle = (block_start_beat / reset_beats).floor().max(0.0) as u64;
            let lookahead_beat = block_end_beat - lp.micro_shift.min(0.0) * step_beats;
            let max_cycle = (lookahead_beat / reset_beats).floor().max(0.0) as u64;

            for cycle in min_cycle..=max_cycle {
                let cycle_origin = (cycle as f64) * reset_beats;
                let next_cycle_origin = ((cycle + 1) as f64) * reset_beats;

                // Estimate first pulse in this cycle that could fall in [block_start_beat, block_end_beat)
                let est_p = ((block_start_beat - cycle_origin) / step_beats - 1.5)
                    .floor()
                    .max(0.0) as u64;

                let mut p = est_p;
                loop {
                    // Stop if this pulse's nominal position belongs to the next reset cycle
                    if cycle_origin + (p as f64) * step_beats >= next_cycle_origin - 1e-9 {
                        break;
                    }

                    let mut t = pulse_beat(cycle_origin, p, step_beats, lp.swing, lp.micro_shift);
                    if just_started && p == 0 && t < block_start_beat && (block_start_beat - t) <= (-lp.micro_shift * step_beats + 1e-6) {
                        t = block_start_beat;
                    }

                    let rel_samples = ((t - block_start_beat) / delta_b).round() as i64;
                    if rel_samples >= num_samples as i64 {
                        break;
                    }

                    if rel_samples >= 0 || (just_started && p == 0 && t >= block_start_beat - 1e-9) {
                        let key = (cycle, p);
                        if self.last_fired_key != Some(key) {
                            // Reset Brownian walker on sync cycle boundary p == 0
                            if p == 0 {
                                let (s_min, _, _) = lp.normalized_window();
                                self.brownian_pos = s_min;
                            }
                            self.last_fired_key = Some(key);
                            let timing = rel_samples.clamp(0, (num_samples - 1) as i64) as u32;
                            let ioi_beats = pulse_ioi_beats(p, step_beats, lp.swing);
                            self.evaluate_pulse_candidate(
                                params,
                                lp,
                                audible,
                                matrix,
                                feedback,
                                p,
                                timing,
                                ioi_beats,
                                delta_b,
                                candidates,
                            );
                        }
                    }

                    p += 1;
                    if p > est_p + 64 {
                        break;
                    }
                }
            }
        } else {
            // SyncReset::Free mode
            let mut guard = 0usize;
            while guard < 64 {
                guard += 1;
                let p = self.free_next_grid_pulse;
                let mut t = pulse_beat(
                    self.free_grid_origin,
                    p,
                    step_beats,
                    lp.swing,
                    lp.micro_shift,
                );
                if (just_started || p == 0) && t < block_start_beat && (block_start_beat - t) <= (-lp.micro_shift * step_beats + 1e-6) {
                    t = block_start_beat;
                }

                let rel_samples = ((t - block_start_beat) / delta_b).round() as i64;
                if rel_samples >= num_samples as i64 {
                    break;
                }

                self.free_next_grid_pulse += 1;
                let seq_p = self.free_seq_counter;
                self.free_seq_counter += 1;

                if rel_samples >= 0 || (just_started && p == 0) {
                    let timing = rel_samples.clamp(0, (num_samples - 1) as i64) as u32;
                    let ioi_beats = pulse_ioi_beats(p, step_beats, lp.swing);
                    self.evaluate_pulse_candidate(
                        params,
                        lp,
                        audible,
                        matrix,
                        feedback,
                        seq_p,
                        timing,
                        ioi_beats,
                        delta_b,
                        candidates,
                    );
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate_pulse_candidate(
        &mut self,
        params: &EngineParamsSnapshot,
        lp: &LaneParamsSnapshot,
        audible: bool,
        matrix: &SharedSequencerState,
        feedback: &UiFeedbackState,
        seq_pulse: u64,
        timing: u32,
        ioi_beats: f64,
        delta_b: f64,
        candidates: &mut LaneBlockCandidates,
    ) {
        let (step_idx, loop_iter) = self.compute_step_for_pulse(lp, seq_pulse);
        feedback.active_step[self.lane_idx].store(step_idx as u8, Ordering::Relaxed);

        if !audible {
            self.prev_step_fired = false;
            return;
        }

        let step = matrix.load_step(self.lane_idx, step_idx);
        if step.state == StepState::Off {
            self.prev_step_fired = false;
            return;
        }

        let cond_pass = self.evaluate_condition(step, loop_iter, params.global_fill);
        if !cond_pass {
            self.prev_step_fired = false;
            return;
        }

        self.prev_step_fired = true;

        let ioi_samples = ((ioi_beats / delta_b).round() as u64).max(1);
        let next_is_tie = self.peek_next_step_is_tie(lp, seq_pulse + 1, matrix);
        let tied_hold = next_is_tie || step.gate_pct >= 100;
        let gate_samples = if tied_hold {
            ioi_samples
        } else {
            ((ioi_samples as f64) * (step.gate_pct as f64 / 100.0))
                .round()
                .max(1.0) as u64
        };

        let note = compute_midi_note(
            lp.voice_mode,
            lp.root_note,
            step.pitch_offset,
            params.root_key,
            params.scale,
            params.scale_mode,
        );

        candidates.push(TriggerCandidate {
            active: true,
            timing,
            step_idx,
            step_state: step.state,
            channel: lp.midi_channel,
            note,
            velocity: step.velocity,
            gate_samples,
            ioi_samples,
            tied_hold,
            ratchet_count: step.ratchet_count,
            ratchet_decay: step.ratchet_decay,
            gate_pct: step.gate_pct,
        });
    }

    /// Pass 2 emission: processes pending ratchets, scheduled NoteOffs, and resolved step candidates in order
    pub fn emit_resolved_candidates(
        &mut self,
        candidates: &LaneBlockCandidates,
        feedback: &UiFeedbackState,
        block_start_abs: u64,
        num_samples: usize,
        out: &mut FixedEventBuffer,
    ) {
        let block_end_abs = block_start_abs + num_samples as u64;

        // 1. Fire any due pending ratchets from previous blocks first (chronologically before new steps)
        self.process_due_ratchets(block_start_abs, block_end_abs, feedback, out);

        // 2. Process resolved step candidates in this block
        for i in 0..candidates.len {
            let c = candidates.items[i];
            if !c.active {
                continue;
            }
            let onset_abs = block_start_abs + c.timing as u64;

            // Fire any pending ratchets scheduled before this step onset
            self.process_due_ratchets(block_start_abs, onset_abs, feedback, out);

            match c.step_state {
                StepState::On => {
                    // Cancel any stale ratchets from an earlier step before starting a new step
                    self.voice.clear_ratchets();

                    let r_count = c.ratchet_count.clamp(1, 4);
                    if r_count == 1 {
                        self.voice.trigger_on(
                            block_start_abs,
                            c.timing,
                            c.channel,
                            c.note,
                            c.velocity,
                            c.gate_samples,
                            c.tied_hold,
                            out,
                        );
                        self.record_fire_feedback(onset_abs, c.velocity, feedback);
                    } else {
                        // Subdivide IOI into r_count equal ratchets with decay/crescendo curve
                        let sub_ioi = (c.ioi_samples / r_count as u64).max(2);
                        let gate_ratio = (c.gate_pct as f64 / 100.0).min(0.95);
                        let sub_gate = ((sub_ioi as f64) * gate_ratio).round().max(1.0) as u64;

                        // Hit 0 fires immediately at c.timing
                        let v0 = ratchet_velocity(c.velocity, 0, r_count, c.ratchet_decay);
                        self.voice.trigger_on(
                            block_start_abs,
                            c.timing,
                            c.channel,
                            c.note,
                            v0,
                            sub_gate,
                            false,
                            out,
                        );
                        self.record_fire_feedback(onset_abs, v0, feedback);

                        // Hits 1..r_count scheduled into fixed PendingRatchet queue
                        for r in 1..r_count {
                            let vr = ratchet_velocity(c.velocity, r, r_count, c.ratchet_decay);
                            let trig_abs = onset_abs + (r as u64) * sub_ioi;
                            self.voice.push_ratchet(PendingRatchet {
                                active: true,
                                trigger_sample_abs: trig_abs,
                                gate_samples: sub_gate,
                                channel: c.channel,
                                note: c.note,
                                velocity: vr,
                            });
                        }

                        // Fire any ratchets from this step that already fall within the current block
                        self.process_due_ratchets(block_start_abs, block_end_abs, feedback, out);
                    }
                }
                StepState::Tie => {
                    self.voice.trigger_tie(
                        block_start_abs,
                        c.timing,
                        c.channel,
                        c.note,
                        c.velocity,
                        c.gate_samples,
                        c.tied_hold,
                        out,
                    );
                }
                StepState::Off => {}
            }
        }

        // 3. Emit any remaining scheduled NoteOffs that expire within this block
        self.voice
            .process_expired_note_off(block_start_abs, block_end_abs, false, out);
    }

    fn process_due_ratchets(
        &mut self,
        block_start_abs: u64,
        limit_abs: u64,
        feedback: &UiFeedbackState,
        out: &mut FixedEventBuffer,
    ) {
        // Process in chronological order without heap allocation
        loop {
            let mut earliest_idx: Option<usize> = None;
            let mut earliest_sample = u64::MAX;

            for (idx, r) in self.voice.ratchets.iter().enumerate() {
                if r.active && r.trigger_sample_abs < limit_abs && r.trigger_sample_abs < earliest_sample {
                    earliest_sample = r.trigger_sample_abs;
                    earliest_idx = Some(idx);
                }
            }

            let Some(idx) = earliest_idx else {
                break;
            };

            let item = self.voice.ratchets[idx];
            self.voice.ratchets[idx].active = false;

            let timing = item.trigger_sample_abs.saturating_sub(block_start_abs) as u32;
            self.voice.trigger_on(
                block_start_abs,
                timing,
                item.channel,
                item.note,
                item.velocity,
                item.gate_samples,
                false,
                out,
            );
            self.record_fire_feedback(item.trigger_sample_abs, item.velocity, feedback);
        }
    }

    #[inline]
    fn record_fire_feedback(&mut self, onset_abs: u64, velocity: u8, feedback: &UiFeedbackState) {
        self.last_fire_sample_abs = Some(onset_abs);
        feedback.last_trig_vel[self.lane_idx].store(velocity, Ordering::Relaxed);
        feedback.trig_counter[self.lane_idx].fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub fn pulse_beat(
    cycle_origin: f64,
    grid_pulse: u64,
    step_beats: f64,
    swing: f64,
    micro_shift: f64,
) -> f64 {
    let swing_offset = if (grid_pulse & 1) == 1 { swing } else { 0.0 };
    cycle_origin + (grid_pulse as f64 + swing_offset + micro_shift) * step_beats
}

#[inline]
pub fn pulse_ioi_beats(grid_pulse: u64, step_beats: f64, swing: f64) -> f64 {
    if (grid_pulse & 1) == 0 {
        (1.0 + swing) * step_beats
    } else {
        (1.0 - swing) * step_beats
    }
}

#[inline]
pub fn ratchet_velocity(base_vel: u8, hit_idx: u8, count: u8, decay_pct: i8) -> u8 {
    let d = (decay_pct as f64) / 100.0;
    let r = hit_idx as f64;
    let n = count.max(1) as f64;
    let factor = if d >= 0.0 {
        1.0 - d * (r / n)
    } else {
        1.0 - d.abs() * ((n - 1.0 - r) / n)
    };
    ((base_vel as f64) * factor).round().clamp(1.0, 127.0) as u8
}
