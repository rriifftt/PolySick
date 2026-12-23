use nih_plug::prelude::NoteEvent;

use crate::params::{
    ClockDivision, EngineMode, InterLaneMode, InterLaneSource, LaneVoiceMode, MusicalScale,
    PlayDirection, PolySickParams, PolyrhythmSpan, RootKey, ScaleQuantizeMode, SyncReset,
};
use crate::state::{MAX_BLOCK_EVENTS, NUM_LANES};

/// Lightweight host-independent transport snapshot for deterministic unit testing
#[derive(Clone, Copy, Debug)]
pub struct TransportSnapshot {
    pub playing: bool,
    pub tempo: f64,
    pub pos_beats: f64,
    pub time_sig_numerator: i32,
    pub time_sig_denominator: i32,
}

impl Default for TransportSnapshot {
    fn default() -> Self {
        Self {
            playing: false,
            tempo: 120.0,
            pos_beats: 0.0,
            time_sig_numerator: 4,
            time_sig_denominator: 4,
        }
    }
}

impl TransportSnapshot {
    #[inline]
    pub fn beats_per_bar(&self) -> f64 {
        let num = self.time_sig_numerator.max(1) as f64;
        let den = self.time_sig_denominator.max(1) as f64;
        4.0 * num / den
    }
}

/// Basic audio block geometry passed into `SequencerEngine::process_block`.
#[derive(Clone, Copy, Debug)]
pub struct AudioBlockInfo {
    pub sample_rate: f32,
    pub num_samples: usize,
}

/// Precomputed per-block timing context shared across lane and CC modulator processing.
#[derive(Clone, Copy, Debug)]
pub struct BlockTiming {
    pub block_start_beat: f64,
    pub delta_b: f64,
    pub num_samples: usize,
    pub beats_per_bar: f64,
    pub sync_reset_beats: Option<f64>,
    pub block_start_abs: u64,
    pub reset_phase: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct LaneParamsSnapshot {
    pub mute: bool,
    pub solo: bool,
    pub midi_channel: u8, // 0..=15
    pub voice_mode: LaneVoiceMode,
    pub root_note: u8, // 0..=127
    pub engine_mode: EngineMode,
    pub start_step: usize, // 0..=31
    pub end_step: usize,   // 0..=31
    pub clock_div: ClockDivision,
    pub polyrhythm_span: PolyrhythmSpan,
    pub direction: PlayDirection,
    pub swing: f64,       // 0.0..=0.75
    pub micro_shift: f64, // -0.50..=+0.50
    pub inter_source: InterLaneSource,
    pub inter_mode: InterLaneMode,
    pub inter_duck_amt: f64, // 0.0..=1.0
    pub cc_enabled: bool,
    pub cc_number: u8, // 0..=119
    pub cc_start_step: usize,
    pub cc_end_step: usize,
    pub cc_clock_div: ClockDivision,
}

impl Default for LaneParamsSnapshot {
    fn default() -> Self {
        Self {
            mute: false,
            solo: false,
            midi_channel: 0,
            voice_mode: LaneVoiceMode::Drum,
            root_note: 36,
            engine_mode: EngineMode::Polymeter,
            start_step: 0,
            end_step: 15,
            clock_div: ClockDivision::Mult1,
            polyrhythm_span: PolyrhythmSpan::Bar1,
            direction: PlayDirection::Forward,
            swing: 0.0,
            micro_shift: 0.0,
            inter_source: InterLaneSource::None,
            inter_mode: InterLaneMode::Off,
            inter_duck_amt: 0.5,
            cc_enabled: false,
            cc_number: 74,
            cc_start_step: 0,
            cc_end_step: 7,
            cc_clock_div: ClockDivision::Mult1,
        }
    }
}

impl LaneParamsSnapshot {
    /// Returns normalized (start_min, end_max, window_len) in 0-based indices
    #[inline]
    pub fn normalized_window(&self) -> (usize, usize, usize) {
        let s_min = self.start_step.min(self.end_step).min(31);
        let s_max = self.start_step.max(self.end_step).min(31);
        (s_min, s_max, s_max - s_min + 1)
    }

    #[inline]
    pub fn normalized_cc_window(&self) -> (usize, usize, usize) {
        let s_min = self.cc_start_step.min(self.cc_end_step).min(31);
        let s_max = self.cc_start_step.max(self.cc_end_step).min(31);
        (s_min, s_max, s_max - s_min + 1)
    }

    #[inline]
    pub fn step_beats(&self, beats_per_bar: f64) -> f64 {
        match self.engine_mode {
            EngineMode::Polymeter => self.clock_div.step_beats(),
            EngineMode::Polyrhythm => {
                let (_, _, len) = self.normalized_window();
                self.polyrhythm_span.span_beats(beats_per_bar) / (len as f64)
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct EngineParamsSnapshot {
    pub sync_reset: SyncReset,
    pub root_key: RootKey,
    pub scale: MusicalScale,
    pub scale_mode: ScaleQuantizeMode,
    pub global_fill: bool,
    pub lanes: [LaneParamsSnapshot; NUM_LANES],
}

impl Default for EngineParamsSnapshot {
    fn default() -> Self {
        Self {
            sync_reset: SyncReset::Free,
            root_key: RootKey::C,
            scale: MusicalScale::NaturalMinor,
            scale_mode: ScaleQuantizeMode::Degree,
            global_fill: false,
            lanes: [LaneParamsSnapshot::default(); NUM_LANES],
        }
    }
}

impl EngineParamsSnapshot {
    pub fn from_params(params: &PolySickParams) -> Self {
        let lanes = std::array::from_fn(|i| {
            let l = &params.lanes[i];
            LaneParamsSnapshot {
                mute: l.mute.value(),
                solo: l.solo.value(),
                midi_channel: (l.midi_channel.value().clamp(1, 16) - 1) as u8,
                voice_mode: l.voice_mode.value(),
                root_note: l.root_note.value().clamp(0, 127) as u8,
                engine_mode: l.engine_mode.value(),
                start_step: (l.start_step.value().clamp(1, 32) - 1) as usize,
                end_step: (l.end_step.value().clamp(1, 32) - 1) as usize,
                clock_div: l.clock_div.value(),
                polyrhythm_span: l.polyrhythm_span.value(),
                direction: l.direction.value(),
                swing: (l.swing.value() as f64 / 100.0).clamp(0.0, 0.75),
                micro_shift: (l.micro_shift.value() as f64 / 100.0).clamp(-0.5, 0.5),
                inter_source: l.inter_source.value(),
                inter_mode: l.inter_mode.value(),
                inter_duck_amt: (l.inter_duck_amt.value() as f64 / 100.0).clamp(0.0, 1.0),
                cc_enabled: l.cc_enabled.value(),
                cc_number: l.cc_number.value().clamp(0, 119) as u8,
                cc_start_step: (l.cc_start_step.value().clamp(1, 32) - 1) as usize,
                cc_end_step: (l.cc_end_step.value().clamp(1, 32) - 1) as usize,
                cc_clock_div: l.cc_clock_div.value(),
            }
        });

        Self {
            sync_reset: params.sync_reset.value(),
            root_key: params.root_key.value(),
            scale: params.scale.value(),
            scale_mode: params.scale_mode.value(),
            global_fill: params.global_fill.value(),
            lanes,
        }
    }

    #[inline]
    pub fn lane_audible(&self, lane_idx: usize) -> bool {
        let any_solo = self.lanes.iter().any(|l| l.solo);
        if any_solo {
            self.lanes[lane_idx].solo
        } else {
            !self.lanes[lane_idx].mute
        }
    }
}

/// Internal zero-alloc MIDI event representation before emitting to nih-plug
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MidiOutEvent {
    NoteOn {
        timing: u32,
        channel: u8,
        note: u8,
        velocity: u8, // 1..=127
    },
    NoteOff {
        timing: u32,
        channel: u8,
        note: u8,
    },
    MidiCC {
        timing: u32,
        channel: u8,
        cc: u8,
        value: f32, // normalized 0.0..=1.0
    },
}

impl MidiOutEvent {
    #[inline]
    pub fn timing(&self) -> u32 {
        match *self {
            Self::NoteOn { timing, .. }
            | Self::NoteOff { timing, .. }
            | Self::MidiCC { timing, .. } => timing,
        }
    }

    #[inline]
    pub fn to_nih_event(self) -> NoteEvent<()> {
        match self {
            Self::NoteOn {
                timing,
                channel,
                note,
                velocity,
            } => NoteEvent::NoteOn {
                timing,
                voice_id: None,
                channel,
                note,
                velocity: (velocity.clamp(1, 127) as f32) / 127.0,
            },
            Self::NoteOff {
                timing,
                channel,
                note,
            } => NoteEvent::NoteOff {
                timing,
                voice_id: None,
                channel,
                note,
                velocity: 0.0,
            },
            Self::MidiCC {
                timing,
                channel,
                cc,
                value,
            } => NoteEvent::MidiCC {
                timing,
                channel,
                cc,
                value: value.clamp(0.0, 1.0),
            },
        }
    }
}

/// Fixed-capacity, stack/inline event buffer with zero heap allocation
pub struct FixedEventBuffer {
    events: [MidiOutEvent; MAX_BLOCK_EVENTS],
    len: usize,
}

impl Default for FixedEventBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl FixedEventBuffer {
    pub const fn new() -> Self {
        Self {
            events: [MidiOutEvent::NoteOff {
                timing: 0,
                channel: 0,
                note: 0,
            }; MAX_BLOCK_EVENTS],
            len: 0,
        }
    }

    #[inline]
    pub fn clear(&mut self) {
        self.len = 0;
    }

    #[inline]
    pub fn push(&mut self, event: MidiOutEvent) {
        if self.len < MAX_BLOCK_EVENTS {
            self.events[self.len] = event;
            self.len += 1;
        }
    }

    #[inline]
    pub fn as_slice(&self) -> &[MidiOutEvent] {
        &self.events[..self.len]
    }

    /// Stable insertion sort by `timing` (preserves NoteOn-before-NoteOff order at identical sample offsets!)
    pub fn sort_stable_by_timing(&mut self) {
        for i in 1..self.len {
            let key = self.events[i];
            let key_t = key.timing();
            let mut j = i;
            while j > 0 && self.events[j - 1].timing() > key_t {
                self.events[j] = self.events[j - 1];
                j -= 1;
            }
            self.events[j] = key;
        }
    }
}
