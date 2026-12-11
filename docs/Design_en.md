# PolySick Detailed Design Document

This document defines the complete software architecture, lock-free data structures, real-time audio/MIDI scheduling algorithms, GUI/UX design, offline Standard MIDI File export, CI/CD pipeline, and verification plan for implementing **PolySick** in Rust (`nih-plug` + `nih_plug_egui`), based on [Spec_en.md](file:///C:/Users/rift/src/PolySick/docs/Spec_en.md).

---

## 1. Architecture Overview & Real-Time Design Principles

### 1.1 Real-Time Safety Guarantees
The audio/MIDI processing thread (`Plugin::process()`) strictly enforces:

1. **Zero Heap Allocations**: No `Vec`, `Box`, `String`, or `HashMap` allocations or reallocations in `process()`. All buffers and event queues use fixed-size inline/stack arrays.
2. **Zero Locks**: No `Mutex`, `RwLock`, or OS blocking synchronization primitives in `process()`. UI ↔ Audio communication is wait-free via `Atomic*` operations.
3. **Zero Syscalls / I/O**: No file I/O, system clock queries, logging, or panic paths inside `process()`.

### 1.2 DAW / Ableton Live VST3 MIDI Routing Compatibility
Under VST3 and Ableton Live rules, **pure MIDI-only VST3 plugins with zero audio I/O are often rejected on MIDI tracks or omitted from `MIDI From` routing menus**. To ensure universal DAW compatibility:

* **VST3 Subcategories**: `Vst3SubCategory::Instrument` and `Vst3SubCategory::Synth` so the plugin loads directly onto MIDI tracks.
* **Dummy Stereo Output Bus**: Declare 0 inputs and 2 outputs (`NonZeroU32::new(2)`) in `AUDIO_IO_LAYOUTS`, and zero-fill the output buffer (silence) in `process()`.

```rust
const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
    main_input_channels: None,
    // AudioIOLayout::main_output_channels has type Option<NonZeroU32>
    main_output_channels: NonZeroU32::new(2),
    aux_input_ports: &[],
    aux_output_ports: &[],
    names: PortNames::const_default(),
}];
```

* **MIDI Configuration**:
  * `MIDI_INPUT = MidiConfig::MidiCCs`
  * `MIDI_OUTPUT = MidiConfig::MidiCCs` (required for emitting `NoteEvent::MidiCC` alongside `NoteOn` / `NoteOff`)
* **Plugin Latency**: `0 samples` (negative micro-timing shift is handled via zero-latency phase offset).

### 1.3 System Data Flow Diagram

```mermaid
flowchart LR
    subgraph DAW["DAW Host (Ableton Live etc.)"]
        Transport["Transport\n(BPM, pos_beats, playing, time_sig)"]
        Automation["VST3 Parameter Automation"]
        ProjectState["Project Save / Load\n(JSON State)"]
        MidiOut["VST3 Event Output\n(NoteOn / NoteOff / MidiCC)"]
    end

    subgraph Shared["Lock-Free Shared Memory (Arc)"]
        Params["PolySickParams\n(nih-plug Atomic Params)"]
        StepMatrix["SharedSequencerState\n([[AtomicU64; 32]; 8] +\n[[AtomicU32; 32]; 8])"]
        UiFeedback["UiFeedbackState\n(Playheads & Trigger Pulses\nAtomicU8 / AtomicU32)"]
    end

    subgraph AudioThread["Audio / MIDI Thread (process)"]
        Engine["SequencerEngine\n(Zero-Alloc / Wait-Free)"]
        Pass1["Pass 1: Per-Lane Timing,\nStep Walk, Prob & Ratchet"]
        Pass2["Pass 2: Inter-Lane Logic\n(Exclude / Duck) & Scale Quantize"]
        CcEngine["CC Modulator Engine\n(Step / S&H / Smooth)"]
        VoiceMgr["Voice & Anti-Hang Tracker"]
    end

    subgraph UiThread["GUI Thread (nih_plug_egui @ 60fps)"]
        MatrixView["8x32 Matrix Grid Widget"]
        BarEditor["Multi-Param Bar Drag Editor"]
        Inspector["Groove / Euclidean / CC Inspector"]
        MidiExport["Offline SMF (.mid) Exporter"]
    end

    Transport --> Engine
    Automation --> Params
    Params --> Engine
    StepMatrix <-->|"AtomicU64 Relaxed"| UiThread
    StepMatrix -->|"AtomicU64 Load"| Engine
    ProjectState <-->|"PersistentField (serde JSON)"| StepMatrix
    Params <-->|"ParamSetter"| UiThread

    Engine --> Pass1 --> Pass2 --> VoiceMgr --> MidiOut
    Engine --> CcEngine --> MidiOut
    Engine -->|"Atomic Store"| UiFeedback
    UiFeedback -->|"Atomic Load"| UiThread
```

---

## 2. Directory & Module Structure

Follows the standard `nih-plug` `cargo xtask bundle` workspace layout:

```text
PolySick/
├── .github/
│   └── workflows/
│       └── build-vst3.yml      # GitHub Actions (Windows x86_64 + macOS Universal Binary CI/CD)
├── .cargo/
│   └── config.toml             # `cargo xtask` alias
├── Cargo.toml                  # Root crate (polysick) + workspace declaration
├── bundler.toml                # VST3 bundle display name ("PolySick")
├── docs/
│   ├── Spec_ja.md              # Requirements Specification (Japanese)
│   ├── Design_ja.md            # Detailed Design Document (Japanese)
│   ├── Spec_en.md              # Requirements Specification (English)
│   └── Design_en.md            # Detailed Design Document (English, this file)
├── xtask/
│   ├── Cargo.toml              # nih_plug_xtask dependency
│   └── src/
│       └── main.rs             # `cargo xtask bundle` entry point
└── src/
    ├── lib.rs                  # PolySick struct, Plugin & Vst3Plugin trait impls
    ├── params.rs               # PolySickParams, LaneParams, parameter enums
    ├── state.rs                # 64-bit packed StepData, SharedSequencerState, PersistentField, UiFeedbackState
    ├── midi_export.rs          # Zero-dependency Standard MIDI File (.mid) Format 0/1 offline exporter
    ├── engine/
    │   ├── mod.rs              # SequencerEngine orchestrator, 2-pass block execution, PPQ jump handling
    │   ├── transport.rs        # Host-independent TransportSnapshot & FixedEventBuffer
    │   ├── lane.rs             # LaneRuntime, phase math, 6 play directions, swing/shift, clock re-anchor
    │   ├── voice.rs            # ActiveVoice, Overlap Legato (TIE), PendingRatchets, anti-hanging-note
    │   ├── scale.rs            # 15 scale interval tables, Degree & SemitoneSnap quantizer
    │   ├── prng.rs             # Zero-alloc Xoshiro128++ PRNG
    │   ├── euclidean.rs        # Stack-only Bjorklund Euclidean rhythm generator
    │   ├── inter_lane.rs       # 2-pass Inter-Lane Exclude / Duck resolver (+/-12ms coincidence window)
    │   └── cc_mod.rs           # Polymetric MIDI CC modulator (Step / S&H / 64-sample Smooth)
    └── editor/
        ├── mod.rs              # create_egui_editor(), resizable 3-pane layout, color theme
        ├── top_bar.rs          # Global bar (Sync, Scale, Fill, Copy/Paste/Clear/Rand, Export MIDI)
        ├── matrix.rs           # 8x32 matrix grid with S/E controls & draggable loop-window handles
        ├── bar_editor.rs       # Multi-tab drag-to-paint bar editor with fast-mouse interpolation
        └── inspector.rs        # Selected lane Groove, Euclidean, Inter-Lane, and CC inspector
```

> **Debug Safety**: Enabling `nih_plug`'s `assert_process_allocs` feature automatically detects and asserts if any accidental heap allocation ever occurs inside `process()`.

---

## 3. Lock-Free State & Atomic Data Structures

### 3.1 Core Constants

```rust
pub const NUM_LANES: usize = 8;
pub const MAX_STEPS: usize = 32;
pub const MAX_RATCHETS: u8 = 4;
pub const MAX_BLOCK_EVENTS: usize = 512;
pub const MAX_LANE_TRIGGERS_PER_BLOCK: usize = 32;
pub const CC_SMOOTH_INTERVAL_SAMPLES: u32 = 64;
```

### 3.2 64-Bit Atomic Packed `StepData`

Packing all 8 fields of a step into a single **8-byte `AtomicU64`** yields wait-free single-instruction reads/writes with zero tearing, while keeping the entire `8 × 32` step matrix to just `2,048 bytes` (L1 cache resident):

| Byte | Bits | Field | Type / Range | Default | Description |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `0` | `0..8` | `state` | `StepState` (`0`: Off, `1`: On, `2`: Tie) | `0` (Off) | Trigger / Tie state |
| `1` | `8..16` | `pitch_offset` | `i8` (`-24..=+24`, UI `-14..=+14`) | `0` | Semitone or scale degree offset |
| `2` | `16..24` | `velocity` | `u8` (`1..=127`) | `100` | MIDI velocity |
| `3` | `24..32` | `gate_pct` | `u8` (`10..=100`) | `50` | Gate length percentage of step IOI |
| `4` | `32..40` | `probability` | `u8` (`0..=100`) | `100` | Trigger probability (%) |
| `5` | `40..48` | `trig_cond` | `TrigCondition` (`0..=19`) | `0` (Prob) | `1:2`..`8:8`, `1st`, `!1st`, `Fill`, `!Fill`, `Prev`, `!Prev` |
| `6` | `48..56` | `ratchet_count` | `u8` (`1..=4`) | `1` | Sub-step retrigger count |
| `7` | `56..64` | `ratchet_decay` | `i8` (`-100..=+100`) | `0` | Ratchet velocity decay (`+`) / crescendo (`-`) curve (%) |

### 3.3 32-Bit Atomic Packed `CcStepData`

Each polymetric CC step (`8 × 32 = 1,024 bytes`) is packed into an `AtomicU32`:
* Byte 0: `mode` (`0`: Hold, `1`: Fixed, `2`: SampleAndHold)
* Byte 1: `value` (`0..=127`, default `64`)
* Byte 2: `rand_depth` (`0..=127`, default `0`)
* Byte 3: `curve` (`0`: Step, `1`: Linear, `2`: SmoothCosine)

### 3.4 Persistence (`PersistentField`) & UI Feedback (`UiFeedbackState`)

* `SharedSequencerHandle(Arc<SharedSequencerState>)` implements `nih_plug::params::persist::PersistentField<'a, SerializedSequencerState>`, converting atomically to/from a versioned (`schema_version: 1`) `serde_json` payload on DAW save/load without any mutexes.
* `UiFeedbackState` uses fixed arrays of `AtomicU8`, `AtomicU32`, `AtomicU64`, and `AtomicBool` to stream playhead steps, trigger pulse counters, BPM, and transport beat position from Audio Thread → UI Thread at 60 fps.

---

## 4. Parameter Design (`#[derive(Params)]`)

* **Global Parameters (5)**: `sync_reset`, `root_key`, `scale`, `scale_mode`, `global_fill`, plus `#[persist]` fields `editor_state` and `seq_state`.
* **Per-Lane Parameters (`#[nested(array, group = "Track")]`, 24 × 8 = 192)**:
  * Routing/Voice: `mute`, `solo`, `midi_channel (1..=16)`, `voice_mode (Drum/Synth)`, `root_note (0..=127)`
  * Timing/Groove: `engine_mode (Polymeter/Polyrhythm)`, `start_step (1..=32)`, `end_step (1..=32)`, `clock_div`, `polyrhythm_span`, `direction`, `swing (0..75%)`, `micro_shift (-50..+50%)`
  * Euclidean: `euclid_steps (1..=32)`, `euclid_pulses (0..=32)`, `euclid_rot (0..=31)`
  * Inter-Lane: `inter_source (None / Track 1..8)`, `inter_mode (Off / Exclude / Duck)`, `inter_duck_amt (0..100%)`
  * CC Modulator: `cc_enabled`, `cc_number (0..=119)`, `cc_start_step (1..=32)`, `cc_end_step (1..=32)`, `cc_clock_div`

---

## 5. Core Engine, Timing & Music Logic Design

### 5.1 Polymeter Divisions & Polyrhythm Tuplet Subdivision

Base DAW time axis is `pos_beats` (1 quarter note = `1.0` beat; `×1 (1/16)` = `0.25` beats).

| Enum Variant | UI Label | `step_beats` | Musical Value (4/4) |
| :--- | :--- | :--- | :--- |
| `Div8` | `/8` | $2.0$ | Half note |
| `Div4` | `/4` | $1.0$ | Quarter note |
| `Div3` | `/3` | $0.75$ | Dotted eighth note |
| `Div2` | `/2` | $0.5$ | Eighth note |
| `Dotted16` | `16D` | $0.375$ | Dotted 16th note (1.5× length) |
| `Mult1` | `x1` | $0.25$ | 16th note (base pulse) |
| `Mult1_5` | `x1.5` | $1/6 \approx 0.1667$ | 8th-note triplet (1.5× speed) |
| `Mult2` | `x2` | $0.125$ | 32nd note |
| `Mult3` | `x3` | $1/12 \approx 0.0833$ | 16th-note triplet (3× speed) |

In **Polyrhythm Mode**, the normalized loop window length $L = s_{\max} - s_{\min} + 1$ equally divides the selected beat span $B_{\text{span}}$ (`1 Beat`, `2 Beats`, `1 Bar`, `2 Bars`, `4 Bars`):
$$\text{step\_beats} = \frac{B_{\text{span}}}{L}$$

### 5.2 Sample-Accurate Phase, Swing, Shift, PPQ Jump & Clock Re-Anchoring

For block size $N$, sample rate $f_s$, and tempo $\text{BPM}$, beats per sample is $\Delta b = \frac{\text{BPM}}{60.0 \cdot f_s}$.

#### 1. Zero-Latency Micro-Timing Shift ($\sigma \in [-0.5, +0.5]$) & Swing ($\omega \in [0, 0.75]$)
Ideal trigger beat for pulse $p$:
$$T(p) = b_{\text{cycle\_start}} + \big(p + \text{swing\_offset}(p) + \sigma\big) \cdot \text{step\_beats}$$
Effective Inter-Onset Interval (IOI) used for gate sizing:
$$\text{IOI}(p) = T(p+1) - T(p) = \begin{cases} (1 + \omega)\cdot\text{step\_beats} & (p \bmod 2 == 0) \\ (1 - \omega)\cdot\text{step\_beats} & (p \bmod 2 == 1) \end{cases}$$

#### 2. DAW Loop Wraparound & Seek PPQ Jump Detection
While `playing == true`, the engine compares block start $b_0$ against expected previous block end $b_{\text{expected}} = b_{\text{prev}} + N_{\text{prev}} \cdot \Delta b_{\text{prev}}$:
* **Backward Jump (Loop Wrap)**: $b_0 < b_{\text{expected}} - 10^{-4}$
* **Forward Jump (Manual Seek)**: $b_0 > b_{\text{expected}} + \max(4 N \Delta b,\ 0.05)$

On any detected PPQ jump, at `timing = 0`:
1. Flush every lane's held/tied `ActiveVoice` with immediate `NoteOff` using the recorded `(active.channel, active.note)`.
2. Clear all `PendingRatchets` and Inter-Lane coincidence history.
3. Re-anchor phase: `SyncReset::Bars(K)` re-derives cycle position directly from $b_0$; `SyncReset::Free` preserves `free_seq_counter` (so polymeters keep evolving across DAW loops) while re-anchoring `free_grid_origin = b_0`.

#### 3. Seamless Clock Division Re-Anchoring Mid-Playback
Each lane tracks `prev_step_beats`. Whenever $|step\_beats - prev\_step\_beats| > 10^{-9}$ while playing (e.g., switching `×1 → ÷4` or `÷4 → ×1` in `SyncReset::Free` mode):
* `free_seq_counter` is preserved so the sequence does not jump back to Step 1.
* `free_next_grid_pulse` is immediately recomputed to the nearest upcoming pulse at or after $b_0$ under the new `step_beats`, preventing both multi-bar stalls (slowing down) and catch-up trigger bursts (speeding up).

### 5.3 Play Directions, Scale Quantizer, TIE/Legato & Anti-Hanging-Note

* **6 Play Directions**: `Forward`, `Reverse`, `Pendulum` (no edge repeat, period $2L-2$), `PendulumRepeat` (period $2L$), `Random`, and `Brownian` (±1 wraparound walk via `Xoshiro128PlusPlus`).
* **15 Musical Scales**: Chromatic, Major, Natural/Harmonic Minor, Dorian, Phrygian, Lydian, Mixolydian, Locrian, Minor/Major Pentatonic, Hirajoshi, In-Sen, Whole Tone, Diminished; supports both `Degree` stepping and `SemitoneSnap`.
* **TIE / Overlap Legato**:
  * Same-pitch `TIE` extends `active.off_sample_abs` with zero retrigger.
  * Different-pitch `TIE` emits **`NoteOn(new)` first, then `NoteOff(old)`** at the exact same sample offset so mono synths glide/slide without retriggering envelopes.
* **Anti-Hanging-Note**: Guaranteed `NoteOff` flush at `timing = 0` on transport stop, DAW PPQ jump, lane Mute, other-lane Solo, or mid-note MIDI Channel change.

### 5.4 Ratchet, Bjorklund Euclidean, 2-Pass Inter-Lane Logic & CC Modulator

* **Ratchet (1–4)**: Subdivides `IOI` into $R$ sub-triggers scheduled in a fixed `[PendingRatchet; 8]` queue per lane with configurable decay/crescendo curve (`-100%..=+100%`).
* **Bjorklund Euclidean (`src/engine/euclidean.rs`)**: Zero-allocation stack-only canonical Bjorklund algorithm on `[bool; 32]` with rotation.
* **2-Pass Inter-Lane Resolution (`src/engine/inter_lane.rs`)**:
  * Pass 1 generates candidate triggers across all 8 lanes; Pass 2 resolves `Exclude` and `Duck` across arbitrary lane orders (including reverse dependencies like Lane 1 watching Lane 8) using a ±12 ms coincidence window and active source gate checks, breaking mutual-exclude cycles deterministically by lower lane index.
* **Polymetric CC Modulator (`src/engine/cc_mod.rs`)**: Independent `cc_start_step`, `cc_end_step`, and `cc_clock_div`, emitting normalized `0.0..=1.0` `NoteEvent::MidiCC` in `Fixed`, `SampleAndHold`, `Linear`, or `SmoothCosine` modes (throttled every 64 samples with `1/256` change threshold).

### 5.5 Offline Standard MIDI File (`.mid`) Export (`src/midi_export.rs`)

Zero-dependency SMF encoder running entirely on the UI thread (zero impact on real-time audio):
* Instantiates a fresh `SequencerEngine` and renders `1 / 2 / 4 / 8 / 16 Bars` offline at `48 kHz` / `480 PPQ`, capturing every Polymeter, Polyrhythm, Groove, Scale, TIE, Ratchet, Inter-Lane, and CC event.
* **3 Ableton Live Export Modes**:
  1. `Track X Only` (SMF Format 0 — drops directly onto a single MIDI clip slot)
  2. `All Tracks Merged` (SMF Format 0 — ideal for Ableton Drum Rack)
  3. `All Tracks Multi-Ch` (SMF Format 1 — tempo track + per-channel tracks)
* Automatically closes any still-open notes at `total_ticks` for seamless clip looping.
* Writes timestamped `.mid` files to `~/Music/PolySick_Exports/` with a 1-click `Open Export Folder` button (Windows Explorer / macOS Finder) for instant drag-and-drop into Ableton Live.

---

## 6. GUI / UX Architecture (`nih_plug_egui` / `egui v0.31`)

* **Default Window Size**: `1180 × 680 px` (resizable).
* **3-Pane Resizable Layout**:
  1. **Top Bar (`46px`)**: Logo, Transport LED/BPM/Bar, Sync Reset, Root Key, Scale, Degree/Snap toggle, `FILL`, Lane Copy/Paste/Clear/Rand, and `Export MIDI` menu.
  2. **Central Panel (8×32 Matrix Overview)**: Auto-fits all 8 track rows cleanly down to the splitter with zero gap (`ScrollArea` safety net at tiny window sizes). Fixed `382px` left control strip per lane (`Select`, `M`, `S`, `DRM/SYN`, `Ch`, `Root`, `Div/PR`, `Dir`, `S` Start, `E` End) aligns all 8 grids and step headers pixel-for-pixel. Interactive loop-window edge drag handles (`6px` grab zone with horizontal resize cursor) + `Ctrl+Click` / Middle-Click (`End`) and `Alt+Click` (`Start`) shortcuts.
  3. **Bottom Panel (`resizable(true)`, default `245px`, range `150..=440px`)**: Left column hosts the 6-tab drag-to-paint `BarGraphEditor` (with fast-mouse linear interpolation and real-time quantized note preview); right column hosts the scrollable Lane Inspector (Window/Mode, Groove, Euclidean, Inter-Lane, CC Mod).

---

## 7. Verification & CI/CD

### 7.1 Unit Test Suite (`cargo test` — 16 tests)
1. `StepData` & `CcStepData` bitpack roundtrip tests.
2. Buffer-size invariance sample-accuracy test (`64` vs `257` vs `1024` samples at `48 kHz / 120 BPM`).
3. Polyrhythm 5-tuplet bar-boundary resync test.
4. `TIE` / Overlap Legato event order test (`NoteOn(new)` strictly before `NoteOff(old)` at identical timing).
5. DAW loop PPQ jump (`15.75 → 0.0` while `playing == true`) anti-hanging-note test.
6. Mid-playback clock division change (`×1 → ÷4` and `÷4 → ×1`) no-stall / no-burst test.
7. Reverse-order Inter-Lane `Exclude` & `Duck` test (Lane 1 & 2 watching Lane 8).
8. Bjorklund Euclidean rhythm & Scale Quantizer tests.
9. SMF Format 0 & Format 1 MIDI export header/payload validation test.

### 7.2 Cross-Platform CI/CD (`.github/workflows/build-vst3.yml`)
All third-party GitHub Actions are pinned to full 40-character commit SHAs:
* **Windows (`windows-latest`)**: `cargo test` → `cargo xtask bundle polysick --release` → `PolySick-windows-x86_64-vst3.zip`.
* **macOS (`macos-latest`)**: `cargo test` → builds `aarch64-apple-darwin` + `x86_64-apple-darwin` → combines via `lipo` into a Universal Binary → ad-hoc signs with `codesign --force --deep --sign -` → packages via `ditto` into `PolySick-macos-universal-vst3.zip`.
* **Automated Releases**: Pushing a `v*` tag automatically publishes a GitHub Release attaching both platform zip archives.
