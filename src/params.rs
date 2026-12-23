use std::sync::Arc;

use nih_plug::prelude::*;
use nih_plug_egui::EguiState;
use serde::{Deserialize, Serialize};

use crate::state::{SharedSequencerHandle, NUM_LANES};

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncReset {
    #[name = "Free"]
    Free,
    #[name = "1 Bar"]
    Bars1,
    #[name = "2 Bars"]
    Bars2,
    #[name = "4 Bars"]
    Bars4,
    #[name = "8 Bars"]
    Bars8,
    #[name = "16 Bars"]
    Bars16,
}

impl SyncReset {
    pub const ALL: &'static [Self] = &[
        Self::Free,
        Self::Bars1,
        Self::Bars2,
        Self::Bars4,
        Self::Bars8,
        Self::Bars16,
    ];

    pub fn bars(self) -> Option<f64> {
        match self {
            Self::Free => None,
            Self::Bars1 => Some(1.0),
            Self::Bars2 => Some(2.0),
            Self::Bars4 => Some(4.0),
            Self::Bars8 => Some(8.0),
            Self::Bars16 => Some(16.0),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Free => "Free",
            Self::Bars1 => "1 Bar",
            Self::Bars2 => "2 Bars",
            Self::Bars4 => "4 Bars",
            Self::Bars8 => "8 Bars",
            Self::Bars16 => "16 Bars",
        }
    }
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RootKey {
    #[name = "C"]
    C,
    #[name = "C#"]
    Cs,
    #[name = "D"]
    D,
    #[name = "D#"]
    Ds,
    #[name = "E"]
    E,
    #[name = "F"]
    F,
    #[name = "F#"]
    Fs,
    #[name = "G"]
    G,
    #[name = "G#"]
    Gs,
    #[name = "A"]
    A,
    #[name = "A#"]
    As,
    #[name = "B"]
    B,
}

impl RootKey {
    pub const ALL: &'static [Self] = &[
        Self::C,
        Self::Cs,
        Self::D,
        Self::Ds,
        Self::E,
        Self::F,
        Self::Fs,
        Self::G,
        Self::Gs,
        Self::A,
        Self::As,
        Self::B,
    ];

    #[inline]
    pub fn semitone(self) -> u8 {
        match self {
            Self::C => 0,
            Self::Cs => 1,
            Self::D => 2,
            Self::Ds => 3,
            Self::E => 4,
            Self::F => 5,
            Self::Fs => 6,
            Self::G => 7,
            Self::Gs => 8,
            Self::A => 9,
            Self::As => 10,
            Self::B => 11,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::C => "C",
            Self::Cs => "C#",
            Self::D => "D",
            Self::Ds => "D#",
            Self::E => "E",
            Self::F => "F",
            Self::Fs => "F#",
            Self::G => "G",
            Self::Gs => "G#",
            Self::A => "A",
            Self::As => "A#",
            Self::B => "B",
        }
    }
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MusicalScale {
    #[name = "Chromatic"]
    Chromatic,
    #[name = "Major"]
    Major,
    #[name = "Natural Minor"]
    NaturalMinor,
    #[name = "Harmonic Minor"]
    HarmonicMinor,
    #[name = "Dorian"]
    Dorian,
    #[name = "Phrygian"]
    Phrygian,
    #[name = "Lydian"]
    Lydian,
    #[name = "Mixolydian"]
    Mixolydian,
    #[name = "Locrian"]
    Locrian,
    #[name = "Minor Pentatonic"]
    MinorPentatonic,
    #[name = "Major Pentatonic"]
    MajorPentatonic,
    #[name = "Hirajoshi"]
    Hirajoshi,
    #[name = "In-Sen"]
    InSen,
    #[name = "Whole Tone"]
    WholeTone,
    #[name = "Diminished"]
    Diminished,
}

impl MusicalScale {
    pub const ALL: &'static [Self] = &[
        Self::Chromatic,
        Self::Major,
        Self::NaturalMinor,
        Self::HarmonicMinor,
        Self::Dorian,
        Self::Phrygian,
        Self::Lydian,
        Self::Mixolydian,
        Self::Locrian,
        Self::MinorPentatonic,
        Self::MajorPentatonic,
        Self::Hirajoshi,
        Self::InSen,
        Self::WholeTone,
        Self::Diminished,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Chromatic => "Chromatic",
            Self::Major => "Major",
            Self::NaturalMinor => "Natural Minor",
            Self::HarmonicMinor => "Harmonic Minor",
            Self::Dorian => "Dorian",
            Self::Phrygian => "Phrygian",
            Self::Lydian => "Lydian",
            Self::Mixolydian => "Mixolydian",
            Self::Locrian => "Locrian",
            Self::MinorPentatonic => "Minor Pentatonic",
            Self::MajorPentatonic => "Major Pentatonic",
            Self::Hirajoshi => "Hirajoshi",
            Self::InSen => "In-Sen",
            Self::WholeTone => "Whole Tone",
            Self::Diminished => "Diminished",
        }
    }
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScaleQuantizeMode {
    #[name = "Degree"]
    Degree,
    #[name = "Semitone Snap"]
    SemitoneSnap,
}

impl ScaleQuantizeMode {
    pub const ALL: &'static [Self] = &[Self::Degree, Self::SemitoneSnap];

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Degree => "Deg",
            Self::SemitoneSnap => "Snap",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Degree => Self::SemitoneSnap,
            Self::SemitoneSnap => Self::Degree,
        }
    }
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaneVoiceMode {
    #[name = "Drum"]
    Drum,
    #[name = "Synth"]
    Synth,
}

impl LaneVoiceMode {
    pub const ALL: &'static [Self] = &[Self::Drum, Self::Synth];

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Drum => "DRM",
            Self::Synth => "SYN",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Drum => Self::Synth,
            Self::Synth => Self::Drum,
        }
    }
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineMode {
    #[name = "Polymeter"]
    Polymeter,
    #[name = "Polyrhythm"]
    Polyrhythm,
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClockDivision {
    #[name = "÷8 (1/2)"]
    Div8,
    #[name = "÷4 (1/4)"]
    Div4,
    #[name = "÷3 (1/8D)"]
    Div3,
    #[name = "÷2 (1/8)"]
    Div2,
    #[name = "1/16D (付点)"]
    Dotted16,
    #[name = "×1 (1/16)"]
    Mult1,
    #[name = "×1.5 (1/8T)"]
    Mult1_5,
    #[name = "×2 (1/32)"]
    Mult2,
    #[name = "×3 (1/16T)"]
    Mult3,
}

impl ClockDivision {
    pub const ALL: &'static [Self] = &[
        Self::Div8,
        Self::Div4,
        Self::Div3,
        Self::Div2,
        Self::Dotted16,
        Self::Mult1,
        Self::Mult1_5,
        Self::Mult2,
        Self::Mult3,
    ];

    /// Returns step length in quarter-note beats
    #[inline]
    pub fn step_beats(self) -> f64 {
        match self {
            Self::Div8 => 2.0,
            Self::Div4 => 1.0,
            Self::Div3 => 0.75,
            Self::Div2 => 0.5,
            Self::Dotted16 => 0.375,
            Self::Mult1 => 0.25,
            Self::Mult1_5 => 1.0 / 6.0,
            Self::Mult2 => 0.125,
            Self::Mult3 => 1.0 / 12.0,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Div8 => "/8",
            Self::Div4 => "/4",
            Self::Div3 => "/3",
            Self::Div2 => "/2",
            Self::Dotted16 => "16D",
            Self::Mult1 => "x1",
            Self::Mult1_5 => "x1.5",
            Self::Mult2 => "x2",
            Self::Mult3 => "x3",
        }
    }
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolyrhythmSpan {
    #[name = "1 Beat"]
    Beats1,
    #[name = "2 Beats"]
    Beats2,
    #[name = "1 Bar"]
    Bar1,
    #[name = "2 Bars"]
    Bars2,
    #[name = "4 Bars"]
    Bars4,
}

impl PolyrhythmSpan {
    pub const ALL: &'static [Self] = &[
        Self::Beats1,
        Self::Beats2,
        Self::Bar1,
        Self::Bars2,
        Self::Bars4,
    ];

    #[inline]
    pub fn span_beats(self, beats_per_bar: f64) -> f64 {
        match self {
            Self::Beats1 => 1.0,
            Self::Beats2 => 2.0,
            Self::Bar1 => beats_per_bar,
            Self::Bars2 => beats_per_bar * 2.0,
            Self::Bars4 => beats_per_bar * 4.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Beats1 => "1 Beat",
            Self::Beats2 => "2 Beats",
            Self::Bar1 => "1 Bar",
            Self::Bars2 => "2 Bars",
            Self::Bars4 => "4 Bars",
        }
    }
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayDirection {
    #[name = "Forward"]
    Forward,
    #[name = "Reverse"]
    Reverse,
    #[name = "Pendulum"]
    Pendulum,
    #[name = "Pendulum (Edge)"]
    PendulumRepeat,
    #[name = "Random"]
    Random,
    #[name = "Brownian"]
    Brownian,
}

impl PlayDirection {
    pub const ALL: &'static [Self] = &[
        Self::Forward,
        Self::Reverse,
        Self::Pendulum,
        Self::PendulumRepeat,
        Self::Random,
        Self::Brownian,
    ];

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Forward => "->",
            Self::Reverse => "<-",
            Self::Pendulum => "<>",
            Self::PendulumRepeat => "<=>",
            Self::Random => "?",
            Self::Brownian => "~",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Forward => Self::Reverse,
            Self::Reverse => Self::Pendulum,
            Self::Pendulum => Self::PendulumRepeat,
            Self::PendulumRepeat => Self::Random,
            Self::Random => Self::Brownian,
            Self::Brownian => Self::Forward,
        }
    }
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InterLaneSource {
    #[name = "None"]
    None,
    #[name = "Track 1"]
    Track1,
    #[name = "Track 2"]
    Track2,
    #[name = "Track 3"]
    Track3,
    #[name = "Track 4"]
    Track4,
    #[name = "Track 5"]
    Track5,
    #[name = "Track 6"]
    Track6,
    #[name = "Track 7"]
    Track7,
    #[name = "Track 8"]
    Track8,
}

impl InterLaneSource {
    pub const ALL: &'static [Self] = &[
        Self::None,
        Self::Track1,
        Self::Track2,
        Self::Track3,
        Self::Track4,
        Self::Track5,
        Self::Track6,
        Self::Track7,
        Self::Track8,
    ];

    #[inline]
    pub fn lane_index(self) -> Option<usize> {
        match self {
            Self::None => None,
            Self::Track1 => Some(0),
            Self::Track2 => Some(1),
            Self::Track3 => Some(2),
            Self::Track4 => Some(3),
            Self::Track5 => Some(4),
            Self::Track6 => Some(5),
            Self::Track7 => Some(6),
            Self::Track8 => Some(7),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Track1 => "Track 1",
            Self::Track2 => "Track 2",
            Self::Track3 => "Track 3",
            Self::Track4 => "Track 4",
            Self::Track5 => "Track 5",
            Self::Track6 => "Track 6",
            Self::Track7 => "Track 7",
            Self::Track8 => "Track 8",
        }
    }
}

#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InterLaneMode {
    #[name = "Off"]
    Off,
    #[name = "Exclude"]
    Exclude,
    #[name = "Duck"]
    Duck,
}

impl InterLaneMode {
    pub const ALL: &'static [Self] = &[Self::Off, Self::Exclude, Self::Duck];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Exclude => "Exclude",
            Self::Duck => "Duck",
        }
    }
}

#[derive(Params)]
pub struct LaneParams {
    #[id = "mute"]
    pub mute: BoolParam,
    #[id = "solo"]
    pub solo: BoolParam,
    #[id = "midi_ch"]
    pub midi_channel: IntParam,
    #[id = "vmode"]
    pub voice_mode: EnumParam<LaneVoiceMode>,
    #[id = "root"]
    pub root_note: IntParam,
    #[id = "emode"]
    pub engine_mode: EnumParam<EngineMode>,
    #[id = "start"]
    pub start_step: IntParam,
    #[id = "end"]
    pub end_step: IntParam,
    #[id = "div"]
    pub clock_div: EnumParam<ClockDivision>,
    #[id = "pr_span"]
    pub polyrhythm_span: EnumParam<PolyrhythmSpan>,
    #[id = "dir"]
    pub direction: EnumParam<PlayDirection>,
    #[id = "swing"]
    pub swing: FloatParam,
    #[id = "shift"]
    pub micro_shift: FloatParam,
    #[id = "euc_st"]
    pub euclid_steps: IntParam,
    #[id = "euc_pl"]
    pub euclid_pulses: IntParam,
    #[id = "euc_rt"]
    pub euclid_rot: IntParam,
    #[id = "il_src"]
    pub inter_source: EnumParam<InterLaneSource>,
    #[id = "il_mode"]
    pub inter_mode: EnumParam<InterLaneMode>,
    #[id = "il_duck"]
    pub inter_duck_amt: FloatParam,
    #[id = "cc_en"]
    pub cc_enabled: BoolParam,
    #[id = "cc_num"]
    pub cc_number: IntParam,
    #[id = "cc_st"]
    pub cc_start_step: IntParam,
    #[id = "cc_end"]
    pub cc_end_step: IntParam,
    #[id = "cc_div"]
    pub cc_clock_div: EnumParam<ClockDivision>,
}

const DEFAULT_ROOT_NOTES: [i32; NUM_LANES] = [36, 38, 42, 46, 36, 48, 60, 60];

pub fn midi_note_name(note: i32) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let n = note.clamp(0, 127);
    let octave = (n / 12) - 2;
    let name = NAMES[(n % 12) as usize];
    format!("{name}{octave}")
}

impl LaneParams {
    pub fn new(lane_idx: usize) -> Self {
        let track_num = lane_idx + 1;
        let default_mode = if lane_idx < 4 {
            LaneVoiceMode::Drum
        } else {
            LaneVoiceMode::Synth
        };
        let default_channel = if lane_idx < 4 { 1 } else { (lane_idx - 2) as i32 };
        let default_root = DEFAULT_ROOT_NOTES[lane_idx];

        Self {
            mute: BoolParam::new(format!("Track {track_num} Mute"), false),
            solo: BoolParam::new(format!("Track {track_num} Solo"), false),
            midi_channel: IntParam::new(
                format!("Track {track_num} MIDI Ch"),
                default_channel,
                IntRange::Linear { min: 1, max: 16 },
            ),
            voice_mode: EnumParam::new(format!("Track {track_num} Voice Mode"), default_mode),
            root_note: IntParam::new(
                format!("Track {track_num} Root Note"),
                default_root,
                IntRange::Linear { min: 0, max: 127 },
            )
            .with_value_to_string(Arc::new(midi_note_name)),
            engine_mode: EnumParam::new(
                format!("Track {track_num} Engine Mode"),
                EngineMode::Polymeter,
            ),
            start_step: IntParam::new(
                format!("Track {track_num} Start Step"),
                1,
                IntRange::Linear { min: 1, max: 32 },
            ),
            end_step: IntParam::new(
                format!("Track {track_num} End Step"),
                16,
                IntRange::Linear { min: 1, max: 32 },
            ),
            clock_div: EnumParam::new(
                format!("Track {track_num} Clock Div"),
                ClockDivision::Mult1,
            ),
            polyrhythm_span: EnumParam::new(
                format!("Track {track_num} Polyrhythm Span"),
                PolyrhythmSpan::Bar1,
            ),
            direction: EnumParam::new(
                format!("Track {track_num} Direction"),
                PlayDirection::Forward,
            ),
            swing: FloatParam::new(
                format!("Track {track_num} Swing"),
                0.0,
                FloatRange::Linear { min: 0.0, max: 75.0 },
            )
            .with_unit("%")
            .with_step_size(0.5),
            micro_shift: FloatParam::new(
                format!("Track {track_num} Micro Shift"),
                0.0,
                FloatRange::Linear {
                    min: -50.0,
                    max: 50.0,
                },
            )
            .with_unit("%")
            .with_step_size(0.5),
            euclid_steps: IntParam::new(
                format!("Track {track_num} Euclid Steps"),
                16,
                IntRange::Linear { min: 1, max: 32 },
            ),
            euclid_pulses: IntParam::new(
                format!("Track {track_num} Euclid Pulses"),
                4,
                IntRange::Linear { min: 0, max: 32 },
            ),
            euclid_rot: IntParam::new(
                format!("Track {track_num} Euclid Rotation"),
                0,
                IntRange::Linear { min: 0, max: 31 },
            ),
            inter_source: EnumParam::new(
                format!("Track {track_num} Inter Source"),
                InterLaneSource::None,
            ),
            inter_mode: EnumParam::new(
                format!("Track {track_num} Inter Mode"),
                InterLaneMode::Off,
            ),
            inter_duck_amt: FloatParam::new(
                format!("Track {track_num} Duck Amount"),
                50.0,
                FloatRange::Linear {
                    min: 0.0,
                    max: 100.0,
                },
            )
            .with_unit("%")
            .with_step_size(1.0),
            cc_enabled: BoolParam::new(format!("Track {track_num} CC Enable"), false),
            cc_number: IntParam::new(
                format!("Track {track_num} CC Number"),
                74,
                IntRange::Linear { min: 0, max: 119 },
            ),
            cc_start_step: IntParam::new(
                format!("Track {track_num} CC Start"),
                1,
                IntRange::Linear { min: 1, max: 32 },
            ),
            cc_end_step: IntParam::new(
                format!("Track {track_num} CC End"),
                8,
                IntRange::Linear { min: 1, max: 32 },
            ),
            cc_clock_div: EnumParam::new(
                format!("Track {track_num} CC Div"),
                ClockDivision::Mult1,
            ),
        }
    }
}

#[derive(Params)]
pub struct PolySickParams {
    #[persist = "editor-state"]
    pub editor_state: Arc<EguiState>,

    #[persist = "seq_state"]
    pub seq_state: SharedSequencerHandle,

    #[id = "sync_reset"]
    pub sync_reset: EnumParam<SyncReset>,

    #[id = "root_key"]
    pub root_key: EnumParam<RootKey>,

    #[id = "scale"]
    pub scale: EnumParam<MusicalScale>,

    #[id = "scale_mode"]
    pub scale_mode: EnumParam<ScaleQuantizeMode>,

    #[id = "global_fill"]
    pub global_fill: BoolParam,

    #[nested(array, group = "Track")]
    pub lanes: [LaneParams; NUM_LANES],
}

impl Default for PolySickParams {
    fn default() -> Self {
        Self {
            editor_state: EguiState::from_size(1180, 680),
            seq_state: SharedSequencerHandle::default(),
            sync_reset: EnumParam::new("Sync Reset", SyncReset::Free),
            root_key: EnumParam::new("Root Key", RootKey::C),
            scale: EnumParam::new("Scale", MusicalScale::NaturalMinor),
            scale_mode: EnumParam::new("Scale Quantize Mode", ScaleQuantizeMode::Degree),
            global_fill: BoolParam::new("Global Fill", false),
            lanes: std::array::from_fn(LaneParams::new),
        }
    }
}
