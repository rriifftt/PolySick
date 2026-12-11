# PolySick User Manual

**PolySick** is an 8-track **Polymeter / Polyrhythm MIDI Sequencer VST3 plugin**.  
From a single instance, you can simultaneously drive a full drum kit and multiple synth/bass instruments with independent loop lengths, clock divisions, tuplet polyrhythms, probabilities, ratchets, Euclidean rhythms, inter-lane logic, and polymetric MIDI CC modulation.

---

## 1. Installation

### Windows
1. Extract the downloaded `.zip` archive.
2. Copy the `PolySick.vst3` folder into your system VST3 directory:
   ```text
   C:\Program Files\Common Files\VST3\
   ```
3. Launch your DAW (or rescan plugins).

### macOS (Apple Silicon & Intel Universal Binary)
1. Extract the downloaded `.zip` archive.
2. Copy `PolySick.vst3` into one of the standard VST3 folders:
   * User folder: `~/Library/Audio/Plug-Ins/VST3/`
   * System folder: `/Library/Audio/Plug-Ins/VST3/`
3. Before launching your DAW for the first time, remove macOS Gatekeeper quarantine attributes in Terminal:
   ```bash
   xattr -cr ~/Library/Audio/Plug-Ins/VST3/PolySick.vst3
   ```
4. Launch your DAW (or rescan plugins).

---

## 2. Setting Up in Ableton Live

PolySick generates MIDI and routes it to instrument tracks in your DAW.

1. Create a new **MIDI Track** and drop **`PolySick`** onto it.
2. Create one or more **Instrument Tracks** (e.g., Drum Rack, Wavetable, Operator, or external synth).
3. In each Instrument Track's **I/O section**:
   * Set **`MIDI From`** (top dropdown) to **`PolySick`** (the track hosting PolySick).
   * Set the **second dropdown** to **`PolySick`** (the plugin's direct MIDI output).
   * Optionally filter by **MIDI Channel** (e.g., `Ch. 2` for a bass synth).
   * Set **Monitor** to **`In`** (or Arm the track).
4. Press Play in Ableton Live to hear PolySick's starter polymeter groove immediately.

> **Default Track Routing**:  
> Tracks 1–4 default to **Drum Mode (Ch 1: Kick=C1, Snare=D1, CH=F#1, OH=A#1)**, and Tracks 5–8 default to **Synth Mode (Ch 2–5)**.

---

## 3. Interface & Controls Guide

The plugin window is resizable, and you can **drag the horizontal divider between the 8-track Matrix and the lower Editor / Inspector panel** to adjust the vertical split to your preference.

### 3.1 Top Bar (Global Controls)
* **Transport LED / BPM / Bar.Beat**: Shows live DAW transport sync status.
* **Sync (Sync Reset)**: Choose `Free` (polymeters evolve continuously) or `1 / 2 / 4 / 8 / 16 Bars` to force-reset all tracks to their `Start Step` on bar boundaries.
* **Key / Scale / `Deg`・`Snap`**: Global scale quantizer applied to all Synth Mode tracks.
  * **`Deg` (Degree Mode)**: Treats per-step Pitch Offset as scale degrees (`+1` = next note in scale).
  * **`Snap` (Semitone Snap)**: Adds semitones and snaps to the nearest in-scale note.
* **`FILL` Button**: Live performance switch that activates `Fill` steps and mutes `!Fill` steps (DAW automatable).
* **Track Utilities (`Copy` / `Paste` / `Clear` / `Rand`)**: Copy, paste, clear, or randomize the currently selected track.
* **`Export MIDI`**: Renders the sequence to a `.mid` file (see Section 4).

### 3.2 8×32 Matrix Overview (Upper Pane)
Each track row provides direct controls on the left:
* **`1–8`**: Click to select the track for the lower Bar Editor & Inspector.
* **`M` / `S`**: Mute / Solo toggles.
* **`DRM` / `SYN`**: Switch between Drum Mode (fixed Root Note) and Synth Mode (per-step pitch + scale quantize).
* **`Ch`**: Output MIDI Channel (`1–16`).
* **Root Note**: Base MIDI note (`C-2`–`G8`; drag vertically to change).
* **Clock Division (Polymeter)**: `/8`, `/4`, `/3`, `/2`, `16D` (dotted 16th), `x1` (1/16), `x1.5` (8th triplet), `x2` (1/32), `x3` (16th triplet). Switching divisions during playback seamlessly re-anchors to the current beat without stalling.
* **Play Direction (`->`, `<-`, `<>`, `<=>`, `?`, `~`)**: Click to cycle `Forward` → `Reverse` → `Pendulum` → `Pendulum (Edge Repeat)` → `Random` → `Brownian` (±1 random walk).
* **`S` / `E` (Start / End)**: Loop window start and end steps (`1–32`).

#### Matrix Mouse Shortcuts

| Action | Result |
| :--- | :--- |
| **Left-Click / Drag** | Paint steps `ON` / `OFF` |
| **Right-Click** or **`Shift + Left-Click`** | Toggle `TIE` (sustains same note; legato/slide on pitch change) |
| **Drag Left/Right Loop Borders** | Resize `Start` / `End` step directly on the grid |
| **`Ctrl + Click`** or **Middle-Click** | Set **`End Step`** directly to the clicked step |
| **`Alt + Click`** | Set **`Start Step`** directly to the clicked step |

### 3.3 Bar Editor (Lower Left)
Click and drag across the 32 columns to freehand-paint per-step values for the selected track:
* **Tabs**: `Velocity` / `Pitch` / `Gate %` / `Prob/Cond` / `Ratchet` / `CC Mod`
* **Right-Click** or **Double-Click**: Reset that step's parameter to its default value.
* **`Prob/Cond` Tab**: Drag for trigger probability (`0–100%`); **`Shift + Click`** to cycle trigger conditions (`1:2`, `2:2`, `1:4`–`4:4`, `1:8`–`8:8`, `1st`, `!1st`, `Fill`, `!Fill`, `Prev`, `!Prev`).
* **`Ratchet` Tab**: Drag for retrigger count (`1–4`); **`Shift + Drag`** for velocity decay/crescendo curve (`-100%` to `+100%`).
* **`CC Mod` Tab**: Drag for CC value (`0–127`); **`Shift + Drag`** for Sample & Hold random depth (`±0–127`).

### 3.4 Lane Inspector (Lower Right)
* **Window / Mode**: Switch between `Polymeter` and `Polyrhythm` (divides a target span of `1 Beat`–`4 Bars` equally by the active step count for 3/5/7/11-tuplets).
* **Groove**: `Swing (0–75%)` and zero-latency `Micro-timing Shift (-50% to +50%)`.
* **Euclidean Generator**: Set `N` (Steps), `K` (Pulses), `R` (Rotation) and click **`Apply`** to generate canonical Bjorklund Euclidean rhythms.
* **Inter-Lane Logic**: Link to a source track (e.g., `Track 1` Kick) to **`Exclude`** (skip coincident triggers) or **`Duck`** (attenuate velocity) on the selected track.
* **CC Modulator**: Outputs MIDI CC on an independent polymetric cycle (`CC#`, Division, `S:`–`E:`) with batch buttons for `All Step`, `All S&H`, and `All Smooth`.

---

## 4. Exporting MIDI for Ableton Live (`Export MIDI`)

Click **`Export MIDI`** in the top-right corner to render the current pattern offline at 480 PPQ — preserving every Polymeter, Polyrhythm, Groove, Scale, TIE/Legato, Ratchet, Inter-Lane, and MIDI CC event.

1. Choose export **Length** (`1B / 2B / 4B / 8B / 16B`).
2. Select the export mode that fits your Ableton Live workflow:
   * **`Track X Only (.mid, 1 Clip)`**: Single-track Format 0 file for the selected track — drop directly into a single MIDI clip slot.
   * **`All Tracks Merged (.mid, Drum Rack)`**: Merges all audible lanes into one Format 0 file — ideal for dropping onto an Ableton Drum Rack track.
   * **`All Tracks Multi-Ch (.mid, Format 1)`**: Multi-track Format 1 file split by MIDI channel — drops across multiple Ableton tracks.
3. Click **`Open Export Folder`** (`~/Music/PolySick_Exports/`) and drag-and-drop the `.mid` file straight into Ableton Live's Session or Arrangement view.

---

## 5. Troubleshooting

* **No sound**: PolySick outputs MIDI only (silent audio bus). Route an instrument track's `MIDI From` to PolySick and enable Monitor `In` or Track Arm.
* **macOS doesn't list PolySick**: Run `xattr -cr ~/Library/Audio/Plug-Ins/VST3/PolySick.vst3` in Terminal and restart your DAW.
