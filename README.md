# PolySick

**PolySick** is an 8-track **Polymeter / Polyrhythm MIDI Sequencer VST3 plugin** built in Rust with [`nih-plug`](https://github.com/robbert-vdh/nih-plug) and `nih_plug_egui`.

Designed for generative electronic music and seamless routing in **Ableton Live** and other VST3 hosts, PolySick drives a full drum kit and multiple synths simultaneously from a single plugin instance with sample-accurate timing and a strictly lock-free, allocation-free audio engine.

---

## Features

* **8 Independent Lanes (Tracks 1–8)** — Per-lane `MIDI Channel (1–16)`, `Root Note`, `Mute / Solo`, and `Drum / Synth` voice modes.
* **Polymeter & Polyrhythm Engines**:
  * **Polymeter Mode**: Arbitrary loop windows (`Start 1..32`, `End 1..32`) and clock divisions (`/8`, `/4`, `/3`, `/2`, `1/16D`, `x1`, `x1.5`, `x2`, `x3`) with seamless mid-playback clock re-anchoring.
  * **Polyrhythm Mode**: Equal N-tuplet subdivision of `1 Beat` to `4 Bars` across the active step window (3/5/7/11-tuplets, etc.).
* **6 Play Directions**: `Forward`, `Reverse`, `Pendulum`, `Pendulum (Edge Repeat)`, `Random`, and `Brownian` (±1 random walk).
* **Zero-Latency Groove**: Per-lane `Swing (0–75%)` and `Micro-timing Shift (-50% to +50%)`, plus global `Sync Reset` (`Free`, `1–16 Bars`) and DAW loop PPQ jump protection (zero hanging notes).
* **Scale Quantizer & Expressive Steps**:
  * Global `Root Key` + **15 Scales** (Major, Natural/Harmonic Minor, Dorian, Phrygian, Lydian, Mixolydian, Locrian, Pentatonics, Hirajoshi, In-Sen, Whole Tone, Diminished, Chromatic) with `Degree` and `Semitone Snap` modes.
  * Per-step `ON / OFF / TIE` (overlap legato/slide), `Velocity`, `Pitch`, `Gate %`, `Probability (0–100%)`, Trigger Conditions (`1:2`–`8:8`, `1st`, `!1st`, `Fill`, `!Fill`, `Prev`, `!Prev`), and `Ratchet (1–4)` with velocity decay/crescendo curves.
* **Generative & Modulation Tools**:
  * **Euclidean Rhythm Generator** (stack-allocated Bjorklund algorithm with rotation).
  * **Inter-Lane Logic** (`Exclude` / `Duck` linked to any reference track with ±12 ms coincidence window).
  * **Polymetric MIDI CC Modulator** (independent loop window & clock division; `Step`, `Sample & Hold`, and smooth cosine interpolation).
* **Offline MIDI Export (`.mid`)**: 1-click export (`1 / 2 / 4 / 8 / 16 Bars`, 480 PPQ) in **Selected Track**, **All Merged (Drum Rack)**, or **Multi-Channel Format 1** for drag-and-drop into Ableton Live.
* **Resizable Dark Modular GUI**: 8×32 matrix with draggable loop-window handles (`Ctrl+Click` / `Alt+Click` shortcuts) and a resizable split-pane bar editor & lane inspector.

---

## Installation

Download the latest release archive for your OS from the **Releases** page (or Actions artifacts):

* **Windows (`PolySick-windows-x86_64-vst3.zip`)**:
  Copy `PolySick.vst3` to `C:\Program Files\Common Files\VST3\`.
* **macOS (`PolySick-macos-universal-vst3.zip` — Apple Silicon & Intel Universal Binary)**:
  Copy `PolySick.vst3` to `~/Library/Audio/Plug-Ins/VST3/` and clear Gatekeeper quarantine once:
  ```bash
  xattr -cr ~/Library/Audio/Plug-Ins/VST3/PolySick.vst3
  ```

### Quick Setup in Ableton Live
1. Drop **PolySick** onto a MIDI track.
2. On your Drum Rack or Synth track, set **`MIDI From`** to **PolySick** (and select **PolySick** in the second dropdown), then set **Monitor** to **`In`**.
3. Press Play in Ableton Live.

---

## Building from Source

### Prerequisites
* Rust (stable toolchain via [`rustup`](https://rustup.rs/))
* **Windows**: Microsoft C++ Build Tools (MSVC linker)
* **macOS**: Xcode Command Line Tools (`xcode-select --install`)

### Commands

```bash
# Run the unit test suite (16 sample-accuracy, timing, legato, PPQ jump & MIDI export tests)
cargo test

# Build the optimized VST3 bundle
cargo xtask bundle polysick --release
```

The compiled plugin bundle is generated at `target/bundled/PolySick.vst3`.

---

## Documentation

| Document | English | Japanese |
| :--- | :--- | :--- |
| **User Manual** | [docs/UserManual_en.md](docs/UserManual_en.md) | [docs/UserManual_ja.md](docs/UserManual_ja.md) |
| **Specification** | [docs/Spec_en.md](docs/Spec_en.md) | [docs/Spec_ja.md](docs/Spec_ja.md) |
| **Detailed Design** | [docs/Design_en.md](docs/Design_en.md) | [docs/Design_ja.md](docs/Design_ja.md) |

---

## License

Licensed under the [GPL-3.0-or-later](https://www.gnu.org/licenses/gpl-3.0.html) license.
