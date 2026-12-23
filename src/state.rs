use std::ops::Deref;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;

use nih_plug::params::persist::PersistentField;
use serde::{Deserialize, Serialize};

pub const NUM_LANES: usize = 8;
pub const MAX_STEPS: usize = 32;
pub const MAX_RATCHETS: u8 = 4;
pub const MAX_BLOCK_EVENTS: usize = 512;
pub const MAX_LANE_TRIGGERS_PER_BLOCK: usize = 32;
pub const CC_SMOOTH_INTERVAL_SAMPLES: u32 = 64;
pub const NO_ACTIVE_STEP: u8 = u8::MAX;
pub const SCHEMA_VERSION: u32 = 1;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepState {
    Off = 0,
    On = 1,
    Tie = 2,
}

impl StepState {
    #[inline]
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::On,
            2 => Self::Tie,
            _ => Self::Off,
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrigCondition {
    Probability = 0,
    First = 1,
    NotFirst = 2,
    Fill = 3,
    NotFill = 4,
    Prev = 5,
    NotPrev = 6,
    Ratio1_2 = 7,
    Ratio2_2 = 8,
    Ratio1_3 = 9,
    Ratio2_3 = 10,
    Ratio3_3 = 11,
    Ratio1_4 = 12,
    Ratio2_4 = 13,
    Ratio3_4 = 14,
    Ratio4_4 = 15,
    Ratio1_8 = 16,
    Ratio2_8 = 17,
    Ratio4_8 = 18,
    Ratio8_8 = 19,
}

impl TrigCondition {
    pub const ALL: &'static [Self] = &[
        Self::Probability,
        Self::First,
        Self::NotFirst,
        Self::Fill,
        Self::NotFill,
        Self::Prev,
        Self::NotPrev,
        Self::Ratio1_2,
        Self::Ratio2_2,
        Self::Ratio1_3,
        Self::Ratio2_3,
        Self::Ratio3_3,
        Self::Ratio1_4,
        Self::Ratio2_4,
        Self::Ratio3_4,
        Self::Ratio4_4,
        Self::Ratio1_8,
        Self::Ratio2_8,
        Self::Ratio4_8,
        Self::Ratio8_8,
    ];

    #[inline]
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::First,
            2 => Self::NotFirst,
            3 => Self::Fill,
            4 => Self::NotFill,
            5 => Self::Prev,
            6 => Self::NotPrev,
            7 => Self::Ratio1_2,
            8 => Self::Ratio2_2,
            9 => Self::Ratio1_3,
            10 => Self::Ratio2_3,
            11 => Self::Ratio3_3,
            12 => Self::Ratio1_4,
            13 => Self::Ratio2_4,
            14 => Self::Ratio3_4,
            15 => Self::Ratio4_4,
            16 => Self::Ratio1_8,
            17 => Self::Ratio2_8,
            18 => Self::Ratio4_8,
            19 => Self::Ratio8_8,
            _ => Self::Probability,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Probability => "Prob%",
            Self::First => "1st",
            Self::NotFirst => "!1st",
            Self::Fill => "Fill",
            Self::NotFill => "!Fill",
            Self::Prev => "Prev",
            Self::NotPrev => "!Prev",
            Self::Ratio1_2 => "1:2",
            Self::Ratio2_2 => "2:2",
            Self::Ratio1_3 => "1:3",
            Self::Ratio2_3 => "2:3",
            Self::Ratio3_3 => "3:3",
            Self::Ratio1_4 => "1:4",
            Self::Ratio2_4 => "2:4",
            Self::Ratio3_4 => "3:4",
            Self::Ratio4_4 => "4:4",
            Self::Ratio1_8 => "1:8",
            Self::Ratio2_8 => "2:8",
            Self::Ratio4_8 => "4:8",
            Self::Ratio8_8 => "8:8",
        }
    }
}

/// 64-bit packed per-step data (fits in a single AtomicU64)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepData {
    pub state: StepState,
    pub pitch_offset: i8,
    pub velocity: u8,
    pub gate_pct: u8,
    pub probability: u8,
    pub trig_cond: TrigCondition,
    pub ratchet_count: u8,
    pub ratchet_decay: i8,
}

impl StepData {
    pub const DEFAULT: Self = Self {
        state: StepState::Off,
        pitch_offset: 0,
        velocity: 100,
        gate_pct: 50,
        probability: 100,
        trig_cond: TrigCondition::Probability,
        ratchet_count: 1,
        ratchet_decay: 0,
    };

    #[inline]
    pub fn to_u64(self) -> u64 {
        u64::from_le_bytes([
            self.state as u8,
            self.pitch_offset.clamp(-24, 24) as u8,
            self.velocity.clamp(1, 127),
            self.gate_pct.clamp(10, 100),
            self.probability.clamp(0, 100),
            self.trig_cond as u8,
            self.ratchet_count.clamp(1, MAX_RATCHETS),
            self.ratchet_decay.clamp(-100, 100) as u8,
        ])
    }

    #[inline]
    pub fn from_u64(raw: u64) -> Self {
        let b = raw.to_le_bytes();
        Self {
            state: StepState::from_u8(b[0]),
            pitch_offset: (b[1] as i8).clamp(-24, 24),
            velocity: b[2].clamp(1, 127),
            gate_pct: b[3].clamp(10, 100),
            probability: b[4].clamp(0, 100),
            trig_cond: TrigCondition::from_u8(b[5]),
            ratchet_count: b[6].clamp(1, MAX_RATCHETS),
            ratchet_decay: (b[7] as i8).clamp(-100, 100),
        }
    }
}

impl Default for StepData {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CcStepMode {
    Hold = 0,
    Fixed = 1,
    SampleAndHold = 2,
}

impl CcStepMode {
    #[inline]
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Hold,
            2 => Self::SampleAndHold,
            _ => Self::Fixed,
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CcCurve {
    Step = 0,
    Linear = 1,
    SmoothCosine = 2,
}

impl CcCurve {
    #[inline]
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Linear,
            2 => Self::SmoothCosine,
            _ => Self::Step,
        }
    }
}

/// 32-bit packed per-step CC modulator data (fits in a single AtomicU32)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CcStepData {
    pub mode: CcStepMode,
    pub value: u8,
    pub rand_depth: u8,
    pub curve: CcCurve,
}

impl CcStepData {
    pub const DEFAULT: Self = Self {
        mode: CcStepMode::Fixed,
        value: 64,
        rand_depth: 0,
        curve: CcCurve::Step,
    };

    #[inline]
    pub fn to_u32(self) -> u32 {
        u32::from_le_bytes([
            self.mode as u8,
            self.value.clamp(0, 127),
            self.rand_depth.clamp(0, 127),
            self.curve as u8,
        ])
    }

    #[inline]
    pub fn from_u32(raw: u32) -> Self {
        let b = raw.to_le_bytes();
        Self {
            mode: CcStepMode::from_u8(b[0]),
            value: b[1].clamp(0, 127),
            rand_depth: b[2].clamp(0, 127),
            curve: CcCurve::from_u8(b[3]),
        }
    }
}

impl Default for CcStepData {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SerializedSequencerState {
    pub schema_version: u32,
    pub steps: [[StepData; MAX_STEPS]; NUM_LANES],
    pub cc_steps: [[CcStepData; MAX_STEPS]; NUM_LANES],
}

impl Default for SerializedSequencerState {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            steps: [[StepData::DEFAULT; MAX_STEPS]; NUM_LANES],
            cc_steps: [[CcStepData::DEFAULT; MAX_STEPS]; NUM_LANES],
        }
    }
}

/// Wait-free shared step matrix between UI thread and Audio thread
pub struct SharedSequencerState {
    pub steps: [[AtomicU64; MAX_STEPS]; NUM_LANES],
    pub cc_steps: [[AtomicU32; MAX_STEPS]; NUM_LANES],
}

impl SharedSequencerState {
    /// Creates an empty all-OFF matrix (ideal for unit tests)
    pub fn empty() -> Self {
        let default_step = StepData::DEFAULT.to_u64();
        let default_cc = CcStepData::DEFAULT.to_u32();
        Self {
            steps: std::array::from_fn(|_| {
                std::array::from_fn(|_| AtomicU64::new(default_step))
            }),
            cc_steps: std::array::from_fn(|_| {
                std::array::from_fn(|_| AtomicU32::new(default_cc))
            }),
        }
    }

    /// Creates a starter polymeter pattern for immediate auditioning in a DAW
    pub fn with_starter_pattern() -> Self {
        let state = Self::empty();
        // Track 1 (Kick): 4-on-the-floor
        for &s in &[0, 4, 8, 12] {
            let mut d = StepData::DEFAULT;
            d.state = StepState::On;
            d.velocity = 115;
            state.store_step(0, s, d);
        }
        // Track 2 (Snare): backbeat
        for &s in &[4, 12] {
            let mut d = StepData::DEFAULT;
            d.state = StepState::On;
            d.velocity = 105;
            state.store_step(1, s, d);
        }
        // Track 3 (Hi-Hat): off-beat & polymetric accents
        for &s in &[0, 2, 4, 6, 8, 10, 12, 14] {
            let mut d = StepData::DEFAULT;
            d.state = StepState::On;
            d.velocity = if s % 4 == 2 { 95 } else { 70 };
            state.store_step(2, s, d);
        }
        state
    }

    #[inline]
    pub fn load_step(&self, lane: usize, step: usize) -> StepData {
        StepData::from_u64(self.steps[lane][step].load(Ordering::Relaxed))
    }

    #[inline]
    pub fn store_step(&self, lane: usize, step: usize, data: StepData) {
        self.steps[lane][step].store(data.to_u64(), Ordering::Relaxed);
    }

    #[inline]
    pub fn load_cc_step(&self, lane: usize, step: usize) -> CcStepData {
        CcStepData::from_u32(self.cc_steps[lane][step].load(Ordering::Relaxed))
    }

    #[inline]
    pub fn store_cc_step(&self, lane: usize, step: usize, data: CcStepData) {
        self.cc_steps[lane][step].store(data.to_u32(), Ordering::Relaxed);
    }

    pub fn load_from_serialized(&self, ser: &SerializedSequencerState) {
        for lane in 0..NUM_LANES {
            for step in 0..MAX_STEPS {
                self.store_step(lane, step, ser.steps[lane][step]);
                self.store_cc_step(lane, step, ser.cc_steps[lane][step]);
            }
        }
    }

    pub fn to_serialized(&self) -> SerializedSequencerState {
        let mut ser = SerializedSequencerState::default();
        for lane in 0..NUM_LANES {
            for step in 0..MAX_STEPS {
                ser.steps[lane][step] = self.load_step(lane, step);
                ser.cc_steps[lane][step] = self.load_cc_step(lane, step);
            }
        }
        ser
    }
}

impl Default for SharedSequencerState {
    fn default() -> Self {
        Self::with_starter_pattern()
    }
}

/// Newtype wrapper around Arc<SharedSequencerState> to implement nih-plug's PersistentField cleanly
#[derive(Clone)]
pub struct SharedSequencerHandle(pub Arc<SharedSequencerState>);

impl Default for SharedSequencerHandle {
    fn default() -> Self {
        Self(Arc::new(SharedSequencerState::default()))
    }
}

impl Deref for SharedSequencerHandle {
    type Target = SharedSequencerState;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<'a> PersistentField<'a, SerializedSequencerState> for SharedSequencerHandle {
    fn set(&self, new_value: SerializedSequencerState) {
        self.0.load_from_serialized(&new_value);
    }

    fn map<F, R>(&self, f: F) -> R
    where
        F: Fn(&SerializedSequencerState) -> R,
    {
        let snapshot = self.0.to_serialized();
        f(&snapshot)
    }
}

/// Lock-free Audio -> UI feedback state (playheads, transport, trigger LEDs)
pub struct UiFeedbackState {
    pub is_playing: AtomicBool,
    pub current_bpm_x100: AtomicU32,
    pub current_beat_bits: AtomicU64,
    pub active_step: [AtomicU8; NUM_LANES],
    pub active_cc_step: [AtomicU8; NUM_LANES],
    pub last_trig_vel: [AtomicU8; NUM_LANES],
    pub trig_counter: [AtomicU32; NUM_LANES],
    pub last_cc_value: [AtomicU8; NUM_LANES],
}

impl Default for UiFeedbackState {
    fn default() -> Self {
        Self {
            is_playing: AtomicBool::new(false),
            current_bpm_x100: AtomicU32::new(12000),
            current_beat_bits: AtomicU64::new(0.0f64.to_bits()),
            active_step: std::array::from_fn(|_| AtomicU8::new(NO_ACTIVE_STEP)),
            active_cc_step: std::array::from_fn(|_| AtomicU8::new(NO_ACTIVE_STEP)),
            last_trig_vel: std::array::from_fn(|_| AtomicU8::new(0)),
            trig_counter: std::array::from_fn(|_| AtomicU32::new(0)),
            last_cc_value: std::array::from_fn(|_| AtomicU8::new(0)),
        }
    }
}

impl UiFeedbackState {
    pub fn reset_playheads(&self) {
        for lane in 0..NUM_LANES {
            self.active_step[lane].store(NO_ACTIVE_STEP, Ordering::Relaxed);
            self.active_cc_step[lane].store(NO_ACTIVE_STEP, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_data_bitpack_roundtrip() {
        let cases = [
            StepData::DEFAULT,
            StepData {
                state: StepState::On,
                pitch_offset: -24,
                velocity: 1,
                gate_pct: 10,
                probability: 0,
                trig_cond: TrigCondition::First,
                ratchet_count: 1,
                ratchet_decay: -100,
            },
            StepData {
                state: StepState::Tie,
                pitch_offset: 24,
                velocity: 127,
                gate_pct: 100,
                probability: 100,
                trig_cond: TrigCondition::Ratio8_8,
                ratchet_count: 4,
                ratchet_decay: 100,
            },
            StepData {
                state: StepState::On,
                pitch_offset: -7,
                velocity: 88,
                gate_pct: 75,
                probability: 42,
                trig_cond: TrigCondition::Fill,
                ratchet_count: 3,
                ratchet_decay: 35,
            },
        ];

        for c in cases {
            let packed = c.to_u64();
            let unpacked = StepData::from_u64(packed);
            assert_eq!(c, unpacked);
        }
    }

    #[test]
    fn cc_step_data_bitpack_roundtrip() {
        let c = CcStepData {
            mode: CcStepMode::SampleAndHold,
            value: 127,
            rand_depth: 45,
            curve: CcCurve::SmoothCosine,
        };
        assert_eq!(c, CcStepData::from_u32(c.to_u32()));
    }
}
