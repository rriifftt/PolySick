# PolySick — Polyllop-Style Polymeter / Polyrhythm MIDI Sequencer VST3 Requirements Specification

## 1. Tech Stack & Development Environment (Rust-Based)

* **Language**: Rust (Edition 2021 / stable)
* **Plugin Framework**: `nih-plug` (via Git repository)
* **GUI Framework**: `nih_plug_egui` (immediate-mode GUI for high-speed matrix rendering and drag-to-paint bar graphs)
* **Build System**: `cargo xtask bundle` (no Visual Studio IDE required; builds cleanly on Windows with MSVC Build Tools or GNU toolchain, and on macOS with Xcode Command Line Tools)
* **Output Format**: **VST3** (`.vst3` bundle format; insertable on MIDI tracks in Ableton Live and other DAWs, routable to other tracks via `MIDI From`)
* **Real-Time Safety Constraints**:
  * Zero heap allocations (`Vec::push`, `Box::new`, etc.) and zero mutex locks inside the audio/MIDI processing thread (`process()`).
  * All sequence states and step arrays use fixed-size arrays (`[[StepData; 32]; 8]`) communicating with the UI thread via `Atomic*` / lock-free primitives.

---

## 2. Full System Specification

### 2.1 Lane Architecture & Output Routing

* **Total Lanes**: **8 Lanes (Tracks 1–8)**
  * A single plugin instance can simultaneously drive a full drum kit (Kick, Snare/Rim, Hat, Perc) alongside multiple synth, bass, or modular voices.
* **Per-Lane MIDI Output Settings**:
  * `MIDI Channel`: `Ch 1` – `Ch 16` (independently assignable per lane)
  * `Base / Root Note`: `0 (C-2)` – `127 (G8)`
  * `Mute` / `Solo` toggles

### 2.2 Timing, Polymeter & Polyrhythm Controls (Per Lane)

* **Engine Mode Switch**:
  1. **Polymeter Mode (Primary)**: Shifts cycle lengths against a shared base pulse using per-lane loop lengths and clock division/multiplication ratios.
  2. **Polyrhythm Mode (Secondary)**: Divides a target beat span (e.g., 1 bar = 4 beats) into `N` equal tuplet subdivisions (triplets, quintuplets, septuplets, 11-tuplets, etc.).
* **Loop Window**:
  * `Start Step`: `1` – `32`
  * `End Step`: `1` – `32` (supports arbitrary sub-loop slicing such as `Start=3, End=11`)
* **Clock Division / Multiplication**:
  * `÷8`, `÷4`, `÷3`, `÷2`, `1/16D (Dotted)`, `×1 (1/16)`, `×1.5 (1/8T)`, `×2 (1/32)`, `×3 (1/16T Triplet)`
* **Play Direction**:
  * `Forward`
  * `Reverse`
  * `Pendulum` (ping-pong, with selectable edge-step repeat on/off)
  * `Random` (uniform random jump within loop window)
  * `Brownian` (±1 step random walk from current position)
* **Sync Reset**:
  * `Free` (continuously evolves across DAW playback) / `1 Bar` / `2 Bars` / `4 Bars` / `8 Bars` / `16 Bars` forced reset to `Start Step`.
* **Groove Controls**:
  * `Swing`: `0%` – `75%` (delays even-numbered pulses)
  * `Micro-timing Shift`: `-50%` – `+50%` (pushes or pulls the entire lane ahead/behind the beat)

### 2.3 Note, Pitch & Scale Controls (Drum & Synth Support)

* **Lane Voice Mode**:
  * **Drum Mode**: Outputs the lane's fixed `Root Note`, ignoring per-step pitch offsets to focus on rhythm, velocity, and probability.
  * **Synth Mode**: Adds per-step `Pitch Offset` (semitones or scale degrees `-14` to `+14`) to the lane root note.
* **Global Scale Quantization**:
  * Configurable `Root Key` (`C`–`B`) + `Scale` (Chromatic, Major, Natural Minor, Harmonic Minor, Dorian, Phrygian, Lydian, Mixolydian, Locrian, Minor/Major Pentatonic, Hirajoshi, In-Sen, Whole Tone, Diminished) automatically snapping all Synth Mode lanes to in-scale notes.
* **Per-Step Parameters (`32 steps × 8 lanes`)**:
  * `Active`: `OFF` / `ON` / `TIE` (connects to previous step for legato/slide articulation)
  * `Pitch / Degree`: Pitch offset
  * `Velocity`: `1` – `127`
  * `Gate Length`: `10%` – `100%`
  * `Probability`: Trigger probability `0%` – `100%` or trigger conditions (`1:2`, `2:2`, `1:4`, `3:4`, `Fill`, `!Fill`, `1st`, `!1st`, `Prev`, `!Prev`, etc.)
  * `Ratchet`: Sub-step retrigger count `1` – `4` (with velocity decay/crescendo curve)

### 2.4 Generative & Modulation Features

* **Euclidean Rhythm Generator**:
  * Per-lane `Steps`, `Pulses`, and `Rotation` generating maximally even patterns immediately via the Bjorklund algorithm.
* **Inter-Lane Conditions**:
  * Linked to a reference lane (e.g., Lane 1 Kick) to either skip triggers (`Exclude`) or attenuate velocity (`Duck`) on target lanes.
* **Polymeter CC Modulator**:
  * Outputs arbitrary MIDI CC (e.g., `CC#74` Cutoff) on an independent polymetric cycle (`Start`/`End` steps and `Clock Div`) supporting fixed steps, Sample & Hold random, and smooth interpolation.

### 2.5 UI / UX & Persistence Requirements

* **Matrix Overview**: 8 lanes × up to 32 steps grid showing loop windows (`Start`–`End`), active/tied steps, and real-time playheads with color coding.
* **Lane Detail Bar Editor**: Drag-to-paint bar graph editor for `Velocity`, `Pitch`, `Gate`, `Probability/Condition`, `Ratchet`, and `CC Mod` on the selected lane.
* **State Serialization**: Full DAW project save/restore of all parameters and the `8 × 32` step matrix using `serde` (JSON).

---

## 3. Phased Implementation Roadmap

| Phase | Milestone | Scope | Completion Criteria |
| --- | --- | --- | --- |
| **Phase 1** | **MVP (Core Polymeter Engine)** | • Rust (`nih-plug` + `nih_plug_egui`) scaffold<br>• 8 lanes × fixed step array<br>• Per-lane `Start/End`, `Division`, `MIDI Ch`, `Root Note`, `Gate`, `Sync Reset`<br>• Sample-accurate MIDI Note On/Off<br>• Matrix ON/OFF + Playhead UI | Loadable as VST3 in Ableton Live; drives 8 polymetric drum/synth lanes simultaneously |
| **Phase 2** | **Groove & Synth Expansion** | • Expand UI to full 32 steps<br>• `Drum / Synth` mode + Global Scale Quantize<br>• Per-step `Pitch`, `Velocity`, `Gate (Tie/Legato)` bar editor<br>• `Reverse / Pendulum / Random / Brownian` + `Swing / Shift` | Capable of authoring basslines, melodies, and swung percussion grooves from a single instance |
| **Phase 3** | **Generative & Probability Engine** | • Per-step `Probability` & `N:M` / `Fill` conditions + `Ratchet`<br>• Bjorklund Euclidean rhythm generator<br>• Per-lane `Polyrhythm Mode` (N-tuplet subdivision) | Self-evolving modular sequencing with polyrhythms, Euclidean fills, and ratchets |
| **Phase 4** | **Modulation & Polish** | • Polymeter MIDI CC modulator (Step / S&H / Smooth)<br>• Inter-lane `Exclude` / `Duck` logic<br>• Lane Copy/Paste/Clear/Randomize & MIDI Export | Full-featured, real-time-safe production release |
