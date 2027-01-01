pub mod cc_mod;
pub mod euclidean;
pub mod inter_lane;
pub mod lane;
pub mod prng;
pub mod scale;
pub mod transport;
pub mod voice;

use std::sync::atomic::Ordering;

use crate::engine::inter_lane::{resolve_inter_lane_conditions, LaneBlockCandidates};
use crate::engine::lane::LaneRuntime;
use crate::engine::transport::{
    AudioBlockInfo, BlockTiming, EngineParamsSnapshot, FixedEventBuffer, TransportSnapshot,
};
use crate::state::{SharedSequencerState, UiFeedbackState, NUM_LANES};

const PPQ_BACKWARD_EPSILON: f64 = 1e-4;

pub struct SequencerEngine {
    pub lanes: [LaneRuntime; NUM_LANES],
    pub candidates: [LaneBlockCandidates; NUM_LANES],
    pub was_playing: bool,
    pub prev_block_start_beat: Option<f64>,
    pub expected_next_beat: Option<f64>,
    pub blocks_since_start: u32,
    pub engine_sample_pos: u64,
}

impl Default for SequencerEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl SequencerEngine {
    pub fn new() -> Self {
        Self {
            lanes: std::array::from_fn(LaneRuntime::new),
            candidates: std::array::from_fn(|_| LaneBlockCandidates::default()),
            was_playing: false,
            prev_block_start_beat: None,
            expected_next_beat: None,
            blocks_since_start: 0,
            engine_sample_pos: 0,
        }
    }

    pub fn reset(&mut self) {
        self.was_playing = false;
        self.prev_block_start_beat = None;
        self.expected_next_beat = None;
        self.blocks_since_start = 0;
        for lane in &mut self.lanes {
            lane.voice = Default::default();
            lane.cc_mod.reset();
            lane.last_fired_key = None;
            lane.last_fire_sample_abs = None;
        }
    }

    /// Processes a single audio block completely lock-free and allocation-free.
    pub fn process_block(
        &mut self,
        transport: &TransportSnapshot,
        params: &EngineParamsSnapshot,
        matrix: &SharedSequencerState,
        feedback: &UiFeedbackState,
        block: AudioBlockInfo,
        out_events: &mut FixedEventBuffer,
    ) {
        out_events.clear();

        let num_samples = block.num_samples;
        let sample_rate = block.sample_rate;
        let bpm = transport.tempo.clamp(20.0, 999.0);
        let sr = (sample_rate as f64).max(1.0);
        let delta_b = bpm / (60.0 * sr);
        let beats_per_bar = transport.beats_per_bar();

        feedback
            .is_playing
            .store(transport.playing, Ordering::Relaxed);
        feedback
            .current_bpm_x100
            .store((bpm * 100.0).round() as u32, Ordering::Relaxed);
        feedback
            .current_beat_bits
            .store(transport.pos_beats.to_bits(), Ordering::Relaxed);

        // Handle Stopped State
        if !transport.playing {
            if self.was_playing {
                for lane in &mut self.lanes {
                    lane.on_transport_stop(out_events);
                }
                feedback.reset_playheads();
            }
            self.was_playing = false;
            self.prev_block_start_beat = None;
            self.expected_next_beat = None;
            self.blocks_since_start = 0;
            self.engine_sample_pos = self.engine_sample_pos.saturating_add(num_samples as u64);
            out_events.sort_stable_by_timing();
            return;
        }

        let sync_reset_beats = params.sync_reset.bars().map(|b| b * beats_per_bar);
        let block_start_beat = if transport.pos_beats.is_finite() {
            transport.pos_beats
        } else {
            0.0
        };
        let block_beats = (num_samples as f64) * delta_b;

        let just_started = !self.was_playing;
        let ppq_jumped = if let (Some(prev), Some(exp)) =
            (self.prev_block_start_beat, self.expected_next_beat)
        {
            // A true backward jump moves strictly earlier than the previous block start
            // (immune to slight host clock jitter, tempo slowdown, or duplicate start pos_beats).
            let backward_jump = block_start_beat < prev - PPQ_BACKWARD_EPSILON;
            let forward_tol = (4.0 * block_beats).max(0.05);
            let forward_jump = block_start_beat > exp + forward_tol;
            backward_jump || forward_jump
        } else {
            false
        };

        if just_started {
            for i in 0..NUM_LANES {
                self.lanes[i].on_transport_start(
                    &params.lanes[i],
                    block_start_beat,
                    beats_per_bar,
                    sync_reset_beats,
                );
            }
        } else if ppq_jumped {
            if self.blocks_since_start <= 2 {
                // DAW transport-start settle (e.g. stale pos_beats on the first 1-2 blocks
                // after Stop -> Start before snapping to the real start position):
                // flush any spurious notes and re-anchor cleanly as a fresh transport start.
                for i in 0..NUM_LANES {
                    self.lanes[i].on_transport_stop(out_events);
                    self.lanes[i].on_transport_start(
                        &params.lanes[i],
                        block_start_beat,
                        beats_per_bar,
                        sync_reset_beats,
                    );
                }
            } else {
                // DAW loop wraparound or user seek: immediately flush all held notes & re-anchor phase
                for i in 0..NUM_LANES {
                    self.lanes[i].on_ppq_jump(
                        &params.lanes[i],
                        block_start_beat,
                        beats_per_bar,
                        sync_reset_beats,
                        out_events,
                    );
                }
            }
        }

        let block_start_abs = self.engine_sample_pos;
        let timing = BlockTiming {
            block_start_beat,
            delta_b,
            num_samples,
            beats_per_bar,
            sync_reset_beats,
            block_start_abs,
            reset_phase: just_started || ppq_jumped,
        };

        // Snapshot prior-block fire times and active gate ends for Inter-Lane Pass 2
        let mut prev_last_fire = [None; NUM_LANES];
        let mut prev_gate_end = [None; NUM_LANES];
        for i in 0..NUM_LANES {
            prev_last_fire[i] = self.lanes[i].last_fire_sample_abs;
            prev_gate_end[i] = self.lanes[i].voice.active_voice.map(|v| v.off_sample_abs);
        }

        // === PASS 1: Per-Lane Candidate Generation ===
        for i in 0..NUM_LANES {
            self.lanes[i].collect_block_candidates(
                params,
                matrix,
                feedback,
                timing,
                out_events,
                &mut self.candidates[i],
            );
        }

        // === PASS 2: Inter-Lane Conditions Resolution (Exclude / Duck) ===
        resolve_inter_lane_conditions(
            params,
            &mut self.candidates,
            &prev_last_fire,
            &prev_gate_end,
            block_start_abs,
            sample_rate,
        );

        // === PASS 3: Voice Emission & CC Modulator ===
        for i in 0..NUM_LANES {
            self.lanes[i].emit_resolved_candidates(
                &self.candidates[i],
                feedback,
                block_start_abs,
                num_samples,
                out_events,
            );

            let audible = params.lane_audible(i);
            self.lanes[i].cc_mod.process_block(
                &params.lanes[i],
                audible,
                matrix,
                feedback,
                timing,
                out_events,
            );
        }

        out_events.sort_stable_by_timing();

        self.was_playing = true;
        self.prev_block_start_beat = Some(block_start_beat);
        self.expected_next_beat = Some(block_start_beat + block_beats);
        self.blocks_since_start = self.blocks_since_start.saturating_add(1);
        self.engine_sample_pos = self.engine_sample_pos.saturating_add(num_samples as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::transport::MidiOutEvent;
    use crate::params::{EngineMode, InterLaneMode, InterLaneSource, LaneVoiceMode, PolyrhythmSpan, SyncReset};
    use crate::state::{StepData, StepState};

    fn run_sim(
        engine: &mut SequencerEngine,
        params: &EngineParamsSnapshot,
        matrix: &SharedSequencerState,
        sr: f32,
        bpm: f64,
        total_samples: usize,
        block_size: usize,
    ) -> Vec<(u64, MidiOutEvent)> {
        let feedback = UiFeedbackState::default();
        let mut buf = FixedEventBuffer::new();
        let mut recorded = Vec::new();
        let delta_b = bpm / (60.0 * sr as f64);

        let mut pos = 0usize;
        while pos < total_samples {
            let n = block_size.min(total_samples - pos);
            let transport = TransportSnapshot {
                playing: true,
                tempo: bpm,
                pos_beats: (pos as f64) * delta_b,
                time_sig_numerator: 4,
                time_sig_denominator: 4,
            };
            engine.process_block(
                &transport,
                params,
                matrix,
                &feedback,
                AudioBlockInfo {
                    sample_rate: sr,
                    num_samples: n,
                },
                &mut buf,
            );
            for &ev in buf.as_slice() {
                recorded.push((pos as u64 + ev.timing() as u64, ev));
            }
            pos += n;
        }
        recorded
    }

    #[test]
    fn sample_accuracy_invariant_across_buffer_sizes() {
        let matrix = SharedSequencerState::empty();
        for s in [0, 2, 3, 5] {
            let mut d = StepData::DEFAULT;
            d.state = StepState::On;
            d.gate_pct = 50;
            matrix.store_step(0, s, d);
        }

        let mut params = EngineParamsSnapshot::default();
        params.lanes[0].end_step = 6; // 7-step polymeter

        let mut results = Vec::new();
        for &bs in &[64usize, 257, 1024] {
            let mut engine = SequencerEngine::new();
            let evs = run_sim(&mut engine, &params, &matrix, 48_000.0, 120.0, 96_000, bs);
            let stripped: Vec<(u64, bool, u8)> = evs
                .into_iter()
                .map(|(abs_s, e)| match e {
                    MidiOutEvent::NoteOn { note, .. } => (abs_s, true, note),
                    MidiOutEvent::NoteOff { note, .. } => (abs_s, false, note),
                    MidiOutEvent::MidiCC { cc, .. } => (abs_s, false, cc),
                })
                .collect();
            results.push(stripped);
        }

        assert!(!results[0].is_empty());
        assert_eq!(results[0], results[1], "buffer 64 vs 257 mismatch");
        assert_eq!(results[0], results[2], "buffer 64 vs 1024 mismatch");
    }

    #[test]
    fn polyrhythm_5_tuplet_resyncs_on_bar_boundary() {
        let matrix = SharedSequencerState::empty();
        for s in 0..5 {
            let mut d = StepData::DEFAULT;
            d.state = StepState::On;
            matrix.store_step(0, s, d);
        }
        let mut params = EngineParamsSnapshot::default();
        params.lanes[0].engine_mode = EngineMode::Polyrhythm;
        params.lanes[0].polyrhythm_span = PolyrhythmSpan::Bar1;
        params.lanes[0].start_step = 0;
        params.lanes[0].end_step = 4; // 5 steps in 1 bar (96,000 samples at 120 BPM, 48kHz)

        let mut engine = SequencerEngine::new();
        let evs = run_sim(&mut engine, &params, &matrix, 48_000.0, 120.0, 100_000, 256);
        let note_ons: Vec<u64> = evs
            .into_iter()
            .filter_map(|(s, e)| matches!(e, MidiOutEvent::NoteOn { .. }).then_some(s))
            .collect();

        // 96,000 / 5 = 19,200 samples per step -> 0, 19200, 38400, 57600, 76800, 96000!
        assert_eq!(note_ons, vec![0, 19_200, 38_400, 57_600, 76_800, 96_000]);
    }

    #[test]
    fn tie_legato_emits_new_note_on_before_old_note_off() {
        let matrix = SharedSequencerState::empty();
        let mut s0 = StepData::DEFAULT;
        s0.state = StepState::On;
        s0.pitch_offset = 0;
        matrix.store_step(0, 0, s0);

        let mut s1 = StepData::DEFAULT;
        s1.state = StepState::Tie;
        s1.pitch_offset = 4; // different pitch
        matrix.store_step(0, 1, s1);

        let mut params = EngineParamsSnapshot {
            scale: crate::params::MusicalScale::Chromatic,
            ..Default::default()
        };
        params.lanes[0].voice_mode = LaneVoiceMode::Synth;
        params.lanes[0].root_note = 48; // C2

        let mut engine = SequencerEngine::new();
        let evs = run_sim(&mut engine, &params, &matrix, 48_000.0, 120.0, 12_000, 256);

        // At sample 6000 (Step 2 onset): NoteOn(52) MUST precede NoteOff(48)
        let at_6000: Vec<MidiOutEvent> = evs
            .into_iter()
            .filter(|(s, _)| *s == 6_000)
            .map(|(_, e)| e)
            .collect();

        assert_eq!(at_6000.len(), 2);
        assert!(matches!(at_6000[0], MidiOutEvent::NoteOn { note: 52, .. }));
        assert!(matches!(at_6000[1], MidiOutEvent::NoteOff { note: 48, .. }));
    }

    #[test]
    fn daw_loop_ppq_jump_flushes_active_note_with_no_hang() {
        let matrix = SharedSequencerState::empty();
        let mut s0 = StepData::DEFAULT;
        s0.state = StepState::On;
        s0.gate_pct = 90;
        matrix.store_step(0, 0, s0);
        // Also put a note right near end of bar 4 (step 15)
        matrix.store_step(0, 15, s0);

        let mut params = EngineParamsSnapshot {
            sync_reset: SyncReset::Bars4,
            ..Default::default()
        };
        params.lanes[0].root_note = 60;

        let feedback = UiFeedbackState::default();
        let mut engine = SequencerEngine::new();
        let mut buf = FixedEventBuffer::new();
        let block = AudioBlockInfo {
            sample_rate: 48_000.0,
            num_samples: 256,
        };

        // Block 1: near end of 4th bar (beat 15.75 -> triggers step 15, note 60 is now sounding!)
        let t1 = TransportSnapshot {
            playing: true,
            tempo: 120.0,
            pos_beats: 15.75,
            time_sig_numerator: 4,
            time_sig_denominator: 4,
        };
        engine.process_block(&t1, &params, &matrix, &feedback, block, &mut buf);
        assert!(buf.as_slice().iter().any(|e| matches!(e, MidiOutEvent::NoteOn { note: 60, .. })));

        // Block 2: DAW loops back to beat 0.00 while playing remains true!
        let t2 = TransportSnapshot {
            playing: true,
            tempo: 120.0,
            pos_beats: 0.0,
            time_sig_numerator: 4,
            time_sig_denominator: 4,
        };
        engine.process_block(&t2, &params, &matrix, &feedback, block, &mut buf);

        // Must immediately emit NoteOff(60) at timing == 0 BEFORE new NoteOn(60) at timing == 0!
        let evs = buf.as_slice();
        assert!(evs.len() >= 2);
        assert!(matches!(evs[0], MidiOutEvent::NoteOff { timing: 0, note: 60, .. }));
        assert!(matches!(evs[1], MidiOutEvent::NoteOn { timing: 0, note: 60, .. }));
    }

    #[test]
    fn inter_lane_exclude_and_duck_reverse_lane_order() {
        let matrix = SharedSequencerState::empty();
        let mut d = StepData::DEFAULT;
        d.state = StepState::On;
        d.velocity = 100;
        matrix.store_step(0, 0, d); // Lane 1 (index 0)
        matrix.store_step(1, 0, d); // Lane 2 (index 1)
        matrix.store_step(7, 0, d); // Lane 8 (index 7) - source lane!

        let mut params = EngineParamsSnapshot::default();
        // Lane 1 excludes when Lane 8 fires
        params.lanes[0].inter_source = InterLaneSource::Track8;
        params.lanes[0].inter_mode = InterLaneMode::Exclude;
        params.lanes[0].root_note = 36;
        // Lane 2 ducks by 50% when Lane 8 fires
        params.lanes[1].inter_source = InterLaneSource::Track8;
        params.lanes[1].inter_mode = InterLaneMode::Duck;
        params.lanes[1].inter_duck_amt = 0.5;
        params.lanes[1].root_note = 38;
        // Lane 8 fires note 60
        params.lanes[7].root_note = 60;

        let mut engine = SequencerEngine::new();
        let evs = run_sim(&mut engine, &params, &matrix, 48_000.0, 120.0, 256, 256);

        let note_ons: Vec<(u8, u8)> = evs
            .into_iter()
            .filter_map(|(_, e)| match e {
                MidiOutEvent::NoteOn { note, velocity, .. } => Some((note, velocity)),
                _ => None,
            })
            .collect();

        // Lane 1 (note 36) excluded, Lane 2 (note 38) ducked to velocity 50, Lane 8 (note 60) at 100
        assert!(!note_ons.iter().any(|&(n, _)| n == 36));
        assert!(note_ons.contains(&(38, 50)));
        assert!(note_ons.contains(&(60, 100)));
    }

    #[test]
    fn clock_division_change_mid_playback_does_not_stall_or_burst() {
        use crate::params::ClockDivision;

        let matrix = SharedSequencerState::empty();
        for s in 0..16 {
            let mut d = StepData::DEFAULT;
            d.state = StepState::On;
            matrix.store_step(0, s, d);
        }

        let mut params = EngineParamsSnapshot {
            sync_reset: SyncReset::Free,
            ..Default::default()
        };
        params.lanes[0].clock_div = ClockDivision::Mult1; // 0.25 beats
        params.lanes[0].root_note = 60;

        let feedback = UiFeedbackState::default();
        let mut engine = SequencerEngine::new();
        let mut buf = FixedEventBuffer::new();
        let sr = 48_000.0f32;
        let bpm = 120.0f64;
        let delta_b = bpm / (60.0 * sr as f64); // 1 beat = 24,000 samples

        // Play at x1 for 8.0 beats (192,000 samples)
        let mut pos = 0usize;
        while pos < 192_000 {
            let n = 256usize.min(192_000 - pos);
            let tr = TransportSnapshot {
                playing: true,
                tempo: bpm,
                pos_beats: pos as f64 * delta_b,
                time_sig_numerator: 4,
                time_sig_denominator: 4,
            };
            engine.process_block(
                &tr,
                &params,
                &matrix,
                &feedback,
                AudioBlockInfo {
                    sample_rate: sr,
                    num_samples: n,
                },
                &mut buf,
            );
            pos += n;
        }

        // Switch clock_div from x1 (0.25) to /4 (1.0 beat) at beat 8.0!
        params.lanes[0].clock_div = ClockDivision::Div4;
        let mut note_on_samples = Vec::new();
        while pos < 192_000 + 48_000 {
            // Next 2.0 beats (beats 8.0..10.0)
            let n = 256usize.min(192_000 + 48_000 - pos);
            let tr = TransportSnapshot {
                playing: true,
                tempo: bpm,
                pos_beats: pos as f64 * delta_b,
                time_sig_numerator: 4,
                time_sig_denominator: 4,
            };
            engine.process_block(
                &tr,
                &params,
                &matrix,
                &feedback,
                AudioBlockInfo {
                    sample_rate: sr,
                    num_samples: n,
                },
                &mut buf,
            );
            for &e in buf.as_slice() {
                if matches!(e, MidiOutEvent::NoteOn { .. }) {
                    note_on_samples.push(pos as u64 + e.timing() as u64);
                }
            }
            pos += n;
        }

        // Must NOT stall! Must fire cleanly at beat 8.0 (192,000) and beat 9.0 (216,000)!
        assert_eq!(note_on_samples, vec![192_000, 216_000]);

        // Now switch back from /4 (1.0) to x1 (0.25) at beat 10.0 -> must NOT burst catch-up notes!
        params.lanes[0].clock_div = ClockDivision::Mult1;
        let mut after_fast = Vec::new();
        let tr = TransportSnapshot {
            playing: true,
            tempo: bpm,
            pos_beats: pos as f64 * delta_b,
            time_sig_numerator: 4,
            time_sig_denominator: 4,
        };
        engine.process_block(
            &tr,
            &params,
            &matrix,
            &feedback,
            AudioBlockInfo {
                sample_rate: sr,
                num_samples: 256,
            },
            &mut buf,
        );
        for &e in buf.as_slice() {
            if matches!(e, MidiOutEvent::NoteOn { .. }) {
                after_fast.push(e.timing());
            }
        }
        // Only a single NoteOn at beat 10.0 (timing == 0), zero burst!
        assert_eq!(after_fast, vec![0]);
    }

    #[test]
    fn stop_then_start_with_negative_preroll_stays_locked_to_beat_grid() {
        let matrix = SharedSequencerState::empty();
        for s in 0..4 {
            let mut d = StepData::DEFAULT;
            d.state = StepState::On;
            d.pitch_offset = s as i8; // Distinct notes 60, 61, 62, 63 to verify step index!
            matrix.store_step(0, s, d);
        }

        let mut params = EngineParamsSnapshot {
            sync_reset: SyncReset::Free,
            scale: crate::params::MusicalScale::Chromatic,
            ..Default::default()
        };
        params.lanes[0].voice_mode = LaneVoiceMode::Synth;
        params.lanes[0].root_note = 60;
        params.lanes[0].end_step = 3; // 4-step loop

        let feedback = UiFeedbackState::default();
        let mut engine = SequencerEngine::new();
        let mut buf = FixedEventBuffer::new();
        let sr = 48_000.0f32;
        let bpm = 120.0f64;
        let delta_b = bpm / (60.0 * sr as f64); // 1 beat = 24,000 samples, 1 step = 6,000 samples
        let block = AudioBlockInfo {
            sample_rate: sr,
            num_samples: 256,
        };

        // 1. Play briefly, then Stop Playback
        let _ = run_sim(&mut engine, &params, &matrix, sr, bpm, 10_000, 256);
        engine.process_block(
            &TransportSnapshot {
                playing: false,
                tempo: bpm,
                pos_beats: 10_000.0 * delta_b,
                time_sig_numerator: 4,
                time_sig_denominator: 4,
            },
            &params,
            &matrix,
            &feedback,
            block,
            &mut buf,
        );

        // 2. Start Playback with negative pre-roll (-1200 samples = -0.05 beats) advancing past 1.0 beat
        let mut note_ons: Vec<(i64, u8)> = Vec::new();
        let mut sample_pos: i64 = -1_200;
        while sample_pos < 24_000 {
            let tr = TransportSnapshot {
                playing: true,
                tempo: bpm,
                pos_beats: (sample_pos as f64) * delta_b,
                time_sig_numerator: 4,
                time_sig_denominator: 4,
            };
            engine.process_block(&tr, &params, &matrix, &feedback, block, &mut buf);
            for &e in buf.as_slice() {
                if let MidiOutEvent::NoteOn { timing, note, .. } = e {
                    note_ons.push((sample_pos + timing as i64, note));
                }
            }
            sample_pos += 256;
        }

        // Must fire step 0..3 at exact beat-grid samples 0, 6000, 12000, 18000, 24000 (none during pre-roll!)
        assert_eq!(
            note_ons,
            vec![(0, 60), (6_000, 61), (12_000, 62), (18_000, 63), (24_000, 60)]
        );
    }

    #[test]
    fn stop_then_start_with_stale_first_block_pos_beats_resyncs_cleanly() {
        let matrix = SharedSequencerState::empty();
        for s in 0..4 {
            let mut d = StepData::DEFAULT;
            d.state = StepState::On;
            d.pitch_offset = s as i8;
            matrix.store_step(0, s, d);
        }

        let mut params = EngineParamsSnapshot {
            sync_reset: SyncReset::Free,
            scale: crate::params::MusicalScale::Chromatic,
            ..Default::default()
        };
        params.lanes[0].voice_mode = LaneVoiceMode::Synth;
        params.lanes[0].root_note = 60;
        params.lanes[0].end_step = 3;

        let feedback = UiFeedbackState::default();
        let mut engine = SequencerEngine::new();
        let mut buf = FixedEventBuffer::new();
        let sr = 48_000.0f32;
        let bpm = 120.0f64;
        let delta_b = bpm / (60.0 * sr as f64);
        let block = AudioBlockInfo {
            sample_rate: sr,
            num_samples: 256,
        };

        // Block 1 after Start Playback still reports stale stop position 7.30
        engine.process_block(
            &TransportSnapshot {
                playing: true,
                tempo: bpm,
                pos_beats: 7.30,
                time_sig_numerator: 4,
                time_sig_denominator: 4,
            },
            &params,
            &matrix,
            &feedback,
            block,
            &mut buf,
        );

        // Block 2+ snaps to actual start beat 0.0 and advances normally
        let mut note_ons: Vec<(u64, u8)> = Vec::new();
        let mut pos = 0usize;
        while pos < 24_000 {
            let tr = TransportSnapshot {
                playing: true,
                tempo: bpm,
                pos_beats: (pos as f64) * delta_b,
                time_sig_numerator: 4,
                time_sig_denominator: 4,
            };
            engine.process_block(&tr, &params, &matrix, &feedback, block, &mut buf);
            for &e in buf.as_slice() {
                if let MidiOutEvent::NoteOn { timing, note, .. } = e {
                    note_ons.push((pos as u64 + timing as u64, note));
                }
            }
            pos += 256;
        }

        assert_eq!(
            note_ons,
            vec![(0, 60), (6_000, 61), (12_000, 62), (18_000, 63), (24_000, 60)]
        );
    }

    #[test]
    fn stop_then_start_with_duplicate_zero_pos_beats_does_not_shift() {
        let matrix = SharedSequencerState::empty();
        for s in 0..4 {
            let mut d = StepData::DEFAULT;
            d.state = StepState::On;
            d.pitch_offset = s as i8;
            matrix.store_step(0, s, d);
        }

        let mut params = EngineParamsSnapshot {
            sync_reset: SyncReset::Free,
            scale: crate::params::MusicalScale::Chromatic,
            ..Default::default()
        };
        params.lanes[0].voice_mode = LaneVoiceMode::Synth;
        params.lanes[0].root_note = 60;
        params.lanes[0].end_step = 3;

        let feedback = UiFeedbackState::default();
        let mut engine = SequencerEngine::new();
        let mut buf = FixedEventBuffer::new();
        let sr = 48_000.0f32;
        let bpm = 120.0f64;
        let delta_b = bpm / (60.0 * sr as f64);
        let block = AudioBlockInfo {
            sample_rate: sr,
            num_samples: 256,
        };

        let mut note_ons: Vec<(u64, u8)> = Vec::new();
        // Block 1 at 0.0 (fires step 0)
        engine.process_block(
            &TransportSnapshot {
                playing: true,
                tempo: bpm,
                pos_beats: 0.0,
                time_sig_numerator: 4,
                time_sig_denominator: 4,
            },
            &params,
            &matrix,
            &feedback,
            block,
            &mut buf,
        );
        for &e in buf.as_slice() {
            if let MidiOutEvent::NoteOn { timing, note, .. } = e {
                note_ons.push((timing as u64, note));
            }
        }

        // Block 2 also at 0.0 (host didn't advance pos_beats yet) -> must NOT double-fire!
        engine.process_block(
            &TransportSnapshot {
                playing: true,
                tempo: bpm,
                pos_beats: 0.0,
                time_sig_numerator: 4,
                time_sig_denominator: 4,
            },
            &params,
            &matrix,
            &feedback,
            block,
            &mut buf,
        );
        for &e in buf.as_slice() {
            if let MidiOutEvent::NoteOn { timing, note, .. } = e {
                note_ons.push((timing as u64, note));
            }
        }

        // Block 3+ advances normally from 256 samples
        let mut pos = 256usize;
        while pos < 18_500 {
            engine.process_block(
                &TransportSnapshot {
                    playing: true,
                    tempo: bpm,
                    pos_beats: (pos as f64) * delta_b,
                    time_sig_numerator: 4,
                    time_sig_denominator: 4,
                },
                &params,
                &matrix,
                &feedback,
                block,
                &mut buf,
            );
            for &e in buf.as_slice() {
                if let MidiOutEvent::NoteOn { timing, note, .. } = e {
                    note_ons.push((pos as u64 + timing as u64, note));
                }
            }
            pos += 256;
        }

        assert_eq!(
            note_ons,
            vec![(0, 60), (6_000, 61), (12_000, 62), (18_000, 63)]
        );
    }

    #[test]
    fn ppq_jump_to_off_grid_beat_in_free_mode_stays_locked_to_daw_grid() {
        let matrix = SharedSequencerState::empty();
        for s in 0..4 {
            let mut d = StepData::DEFAULT;
            d.state = StepState::On;
            matrix.store_step(0, s, d);
        }

        let mut params = EngineParamsSnapshot {
            sync_reset: SyncReset::Free,
            ..Default::default()
        };
        params.lanes[0].root_note = 60;
        params.lanes[0].end_step = 3;

        let feedback = UiFeedbackState::default();
        let mut engine = SequencerEngine::new();
        let mut buf = FixedEventBuffer::new();
        let sr = 48_000.0f32;
        let bpm = 120.0f64;
        let delta_b = bpm / (60.0 * sr as f64); // 1 beat = 24,000 samples
        let block = AudioBlockInfo {
            sample_rate: sr,
            num_samples: 256,
        };

        // Play 1 full beat (well past startup settle window)
        let _ = run_sim(&mut engine, &params, &matrix, sr, bpm, 24_000, 256);

        // Seek to off-grid beat 4.03 (96,720 samples) and play to beat 4.55 (109,200 samples)
        let mut note_on_samples: Vec<u64> = Vec::new();
        let mut pos = 96_720usize;
        while pos < 109_200 {
            engine.process_block(
                &TransportSnapshot {
                    playing: true,
                    tempo: bpm,
                    pos_beats: (pos as f64) * delta_b,
                    time_sig_numerator: 4,
                    time_sig_denominator: 4,
                },
                &params,
                &matrix,
                &feedback,
                block,
                &mut buf,
            );
            for &e in buf.as_slice() {
                if let MidiOutEvent::NoteOn { timing, .. } = e {
                    note_on_samples.push(pos as u64 + timing as u64);
                }
            }
            pos += 256;
        }

        // Must stay locked to DAW 16th-note grid: beat 4.25 (102,000) and beat 4.50 (108,000)
        assert_eq!(note_on_samples, vec![102_000, 108_000]);
    }
}
