use std::fs;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

use crate::engine::transport::{
    EngineParamsSnapshot, FixedEventBuffer, MidiOutEvent, TransportSnapshot,
};
use crate::engine::SequencerEngine;
use crate::params::PolySickParams;
use crate::state::{UiFeedbackState, NUM_LANES};

pub const MIDI_PPQ: u16 = 480;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiExportScope {
    /// Single-track Format 0: only the currently selected lane (drops cleanly onto 1 Ableton MIDI clip)
    SelectedTrack(usize),
    /// Single-track Format 0: all audible lanes merged (ideal for Ableton Drum Rack)
    AllMerged,
    /// Multi-track Format 1: 1 MIDI track per audible lane (splits across multiple Ableton tracks)
    AllMultiTrack,
    /// Single-track Format 0: chosen lanes merged into 1 clip
    SelectedLanesMerged([bool; NUM_LANES]),
    /// Multi-track Format 1: chosen lanes split by MIDI channel
    SelectedLanesMultiTrack([bool; NUM_LANES]),
}

/// Formats a compact filename/track tag for a lane selection mask (e.g. "All", "T3", "T1-2-5").
pub fn format_lane_mask_tag(mask: &[bool; NUM_LANES]) -> String {
    let selected: Vec<usize> = mask
        .iter()
        .enumerate()
        .filter_map(|(i, &on)| on.then_some(i + 1))
        .collect();
    if selected.is_empty() {
        "None".to_string()
    } else if selected.len() == NUM_LANES {
        "All".to_string()
    } else {
        let joined: Vec<String> = selected.iter().map(|n| n.to_string()).collect();
        format!("T{}", joined.join("-"))
    }
}

#[derive(Clone, Copy, Debug)]
struct RawMidiEvent {
    tick: u32,
    bytes: [u8; 3],
    len: u8,
}

/// Renders `bars` bars offline using `SequencerEngine` and encodes a Standard MIDI File (.mid)
pub fn render_midi_bytes(
    params: &PolySickParams,
    bpm: f64,
    bars: u32,
    scope: MidiExportScope,
) -> Vec<u8> {
    let bpm = bpm.clamp(20.0, 999.0);
    let bars = bars.clamp(1, 32);
    let beats_per_bar = 4.0_f64;
    let total_beats = bars as f64 * beats_per_bar;
    let total_ticks = (total_beats * MIDI_PPQ as f64).round() as u32;

    let mut snap = EngineParamsSnapshot::from_params(params);
    match scope {
        MidiExportScope::SelectedTrack(sel) => {
            for i in 0..NUM_LANES {
                snap.lanes[i].solo = i == sel;
                snap.lanes[i].mute = i != sel;
            }
        }
        MidiExportScope::SelectedLanesMerged(mask)
        | MidiExportScope::SelectedLanesMultiTrack(mask) => {
            for i in 0..NUM_LANES {
                snap.lanes[i].solo = mask[i];
                snap.lanes[i].mute = !mask[i];
            }
        }
        MidiExportScope::AllMerged | MidiExportScope::AllMultiTrack => {}
    }

    // Offline render at 48 kHz in 256-sample blocks so all timing/ratchet/CC/inter-lane logic is 100% identical to live playback
    let sr = 48_000.0_f32;
    let delta_b = bpm / (60.0 * sr as f64);
    let total_samples = (total_beats / delta_b).ceil() as usize;

    let mut engine = SequencerEngine::new();
    let dummy_feedback = UiFeedbackState::default();
    let mut ev_buf = FixedEventBuffer::new();

    // Collect events bucketed by MIDI channel (or track)
    let is_multi_track = matches!(
        scope,
        MidiExportScope::AllMultiTrack | MidiExportScope::SelectedLanesMultiTrack(_)
    );
    let mut lane_events: Vec<Vec<RawMidiEvent>> = if is_multi_track {
        vec![Vec::new(); 16]
    } else {
        vec![Vec::new()]
    };

    // Track active notes per channel to ensure clean NoteOff at clip end (prevents hanging clips in Ableton)
    let mut open_notes: [[bool; 128]; 16] = [[false; 128]; 16];

    let mut pos = 0usize;
    while pos < total_samples {
        let n = 256usize.min(total_samples - pos);
        let transport = TransportSnapshot {
            playing: true,
            tempo: bpm,
            pos_beats: (pos as f64) * delta_b,
            time_sig_numerator: 4,
            time_sig_denominator: 4,
        };
        engine.process_block(
            &transport,
            &snap,
            &params.seq_state,
            &dummy_feedback,
            sr,
            n,
            &mut ev_buf,
        );

        for &ev in ev_buf.as_slice() {
            let abs_sample = pos + ev.timing() as usize;
            let beat = (abs_sample as f64) * delta_b;
            let tick = ((beat * MIDI_PPQ as f64).round() as u32).min(total_ticks);

            let (ch, raw) = match ev {
                MidiOutEvent::NoteOn {
                    channel,
                    note,
                    velocity,
                    ..
                } => {
                    let ch = channel & 0x0F;
                    let note = note & 0x7F;
                    open_notes[ch as usize][note as usize] = true;
                    (
                        ch,
                        RawMidiEvent {
                            tick,
                            bytes: [0x90 | ch, note, velocity.clamp(1, 127)],
                            len: 3,
                        },
                    )
                }
                MidiOutEvent::NoteOff { channel, note, .. } => {
                    let ch = channel & 0x0F;
                    let note = note & 0x7F;
                    open_notes[ch as usize][note as usize] = false;
                    (
                        ch,
                        RawMidiEvent {
                            tick,
                            bytes: [0x80 | ch, note, 0],
                            len: 3,
                        },
                    )
                }
                MidiOutEvent::MidiCC {
                    channel, cc, value, ..
                } => {
                    let ch = channel & 0x0F;
                    let val7 = (value.clamp(0.0, 1.0) * 127.0).round() as u8;
                    (
                        ch,
                        RawMidiEvent {
                            tick,
                            bytes: [0xB0 | ch, cc & 0x7F, val7 & 0x7F],
                            len: 3,
                        },
                    )
                }
            };

            if is_multi_track {
                lane_events[ch as usize].push(raw);
            } else {
                lane_events[0].push(raw);
            }
        }
        pos += n;
    }

    // Close any still-open notes cleanly at total_ticks so Ableton Live clip loops seamlessly
    for ch in 0..16u8 {
        for note in 0..128u8 {
            if open_notes[ch as usize][note as usize] {
                let off = RawMidiEvent {
                    tick: total_ticks,
                    bytes: [0x80 | ch, note, 0],
                    len: 3,
                };
                if is_multi_track {
                    lane_events[ch as usize].push(off);
                } else {
                    lane_events[0].push(off);
                }
            }
        }
    }

    match scope {
        MidiExportScope::AllMultiTrack | MidiExportScope::SelectedLanesMultiTrack(_) => {
            let mut tracks: Vec<Vec<u8>> = Vec::new();
            tracks.push(build_tempo_track(bpm));
            for (ch, mut evs) in lane_events.into_iter().enumerate() {
                if !evs.is_empty() {
                    evs.sort_by_key(|e| e.tick);
                    tracks.push(build_note_track(
                        &format!("PolySick Ch {}", ch + 1),
                        &evs,
                        total_ticks,
                    ));
                }
            }
            encode_smf(1, MIDI_PPQ, &tracks)
        }
        MidiExportScope::SelectedTrack(sel) => {
            let mut evs = lane_events.remove(0);
            evs.sort_by_key(|e| e.tick);
            let track = build_single_track_with_tempo(
                &format!("PolySick Track {}", sel + 1),
                bpm,
                &evs,
                total_ticks,
            );
            encode_smf(0, MIDI_PPQ, &[track])
        }
        MidiExportScope::AllMerged => {
            let mut evs = lane_events.remove(0);
            evs.sort_by_key(|e| e.tick);
            let track = build_single_track_with_tempo("PolySick All", bpm, &evs, total_ticks);
            encode_smf(0, MIDI_PPQ, &[track])
        }
        MidiExportScope::SelectedLanesMerged(mask) => {
            let mut evs = lane_events.remove(0);
            evs.sort_by_key(|e| e.tick);
            let tag = format_lane_mask_tag(&mask);
            let track =
                build_single_track_with_tempo(&format!("PolySick {tag}"), bpm, &evs, total_ticks);
            encode_smf(0, MIDI_PPQ, &[track])
        }
    }
}

/// Returns the default export directory (~/Music/PolySick_Exports or fallback to temp dir)
pub fn export_directory() -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Music").join("PolySick_Exports")
}

/// Exports a .mid file into `export_directory()` and returns the created file path
pub fn export_midi_to_disk(
    params: &PolySickParams,
    feedback: &UiFeedbackState,
    bars: u32,
    scope: MidiExportScope,
) -> Result<PathBuf, String> {
    if let MidiExportScope::SelectedLanesMerged(mask)
    | MidiExportScope::SelectedLanesMultiTrack(mask) = scope
    {
        if !mask.iter().any(|&on| on) {
            return Err("No tracks selected".to_string());
        }
    }

    let bpm = (feedback.current_bpm_x100.load(Ordering::Relaxed) as f64 / 100.0).clamp(20.0, 999.0);
    let data = render_midi_bytes(params, bpm, bars, scope);

    let dir = export_directory();
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create export dir: {e}"))?;

    let scope_tag = match scope {
        MidiExportScope::SelectedTrack(sel) => format!("T{}", sel + 1),
        MidiExportScope::AllMerged => "Merged".to_string(),
        MidiExportScope::AllMultiTrack => "MultiCh".to_string(),
        MidiExportScope::SelectedLanesMerged(mask) => {
            let tag = format_lane_mask_tag(&mask);
            let count = mask.iter().filter(|&&on| on).count();
            if count == 1 {
                tag
            } else {
                format!("{tag}_Merged")
            }
        }
        MidiExportScope::SelectedLanesMultiTrack(mask) => {
            let tag = format_lane_mask_tag(&mask);
            format!("{tag}_MultiCh")
        }
    };
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let filename = format!("PolySick_{scope_tag}_{bars}bars_{:.0}bpm_{ts}.mid", bpm);
    let path = dir.join(filename);
    fs::write(&path, data).map_err(|e| format!("Failed to write MIDI file: {e}"))?;
    Ok(path)
}

/// Opens the export folder in the OS file manager (Explorer on Windows / Finder on macOS)
pub fn open_export_folder() {
    let dir = export_directory();
    let _ = fs::create_dir_all(&dir);
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(&dir).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
    }
}

fn write_vlq(out: &mut Vec<u8>, mut value: u32) {
    let mut buf = [0u8; 4];
    let mut i = 0;
    buf[i] = (value & 0x7F) as u8;
    value >>= 7;
    while value > 0 {
        i += 1;
        buf[i] = ((value & 0x7F) as u8) | 0x80;
        value >>= 7;
    }
    while i > 0 {
        out.push(buf[i]);
        i -= 1;
    }
    out.push(buf[0]);
}

fn push_tempo_and_timesig(data: &mut Vec<u8>, bpm: f64) {
    // Time signature 4/4 at delta 0
    data.extend_from_slice(&[0x00, 0xFF, 0x58, 0x04, 0x04, 0x02, 0x18, 0x08]);
    // Tempo meta event at delta 0 (microseconds per quarter note)
    let us_per_beat = ((60_000_000.0 / bpm).round() as u32).clamp(1, 0x00FF_FFFF);
    data.extend_from_slice(&[
        0x00,
        0xFF,
        0x51,
        0x03,
        ((us_per_beat >> 16) & 0xFF) as u8,
        ((us_per_beat >> 8) & 0xFF) as u8,
        (us_per_beat & 0xFF) as u8,
    ]);
}

fn push_track_name(data: &mut Vec<u8>, name: &str) {
    let bytes = name.as_bytes();
    data.push(0x00);
    data.push(0xFF);
    data.push(0x03);
    write_vlq(data, bytes.len() as u32);
    data.extend_from_slice(bytes);
}

fn build_tempo_track(bpm: f64) -> Vec<u8> {
    let mut data = Vec::new();
    push_track_name(&mut data, "PolySick Tempo");
    push_tempo_and_timesig(&mut data, bpm);
    data.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]); // End of Track
    data
}

fn build_note_track(name: &str, events: &[RawMidiEvent], end_tick: u32) -> Vec<u8> {
    let mut data = Vec::new();
    push_track_name(&mut data, name);
    let mut last_tick = 0u32;
    for ev in events {
        let delta = ev.tick.saturating_sub(last_tick);
        write_vlq(&mut data, delta);
        data.extend_from_slice(&ev.bytes[..ev.len as usize]);
        last_tick = ev.tick;
    }
    let tail = end_tick.saturating_sub(last_tick);
    write_vlq(&mut data, tail);
    data.extend_from_slice(&[0xFF, 0x2F, 0x00]); // End of Track
    data
}

fn build_single_track_with_tempo(
    name: &str,
    bpm: f64,
    events: &[RawMidiEvent],
    end_tick: u32,
) -> Vec<u8> {
    let mut data = Vec::new();
    push_track_name(&mut data, name);
    push_tempo_and_timesig(&mut data, bpm);
    let mut last_tick = 0u32;
    for ev in events {
        let delta = ev.tick.saturating_sub(last_tick);
        write_vlq(&mut data, delta);
        data.extend_from_slice(&ev.bytes[..ev.len as usize]);
        last_tick = ev.tick;
    }
    let tail = end_tick.saturating_sub(last_tick);
    write_vlq(&mut data, tail);
    data.extend_from_slice(&[0xFF, 0x2F, 0x00]); // End of Track
    data
}

fn encode_smf(format: u16, ppq: u16, tracks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    // MThd header
    out.extend_from_slice(b"MThd");
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&format.to_be_bytes());
    out.extend_from_slice(&(tracks.len() as u16).to_be_bytes());
    out.extend_from_slice(&ppq.to_be_bytes());

    for track in tracks {
        out.extend_from_slice(b"MTrk");
        out.extend_from_slice(&(track.len() as u32).to_be_bytes());
        out.extend_from_slice(track);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi_export_generates_valid_smf_headers_and_notes() {
        let params = PolySickParams::default();
        let smf0 = render_midi_bytes(&params, 120.0, 2, MidiExportScope::AllMerged);
        assert_eq!(&smf0[0..4], b"MThd");
        assert_eq!(u16::from_be_bytes([smf0[8], smf0[9]]), 0); // Format 0
        assert_eq!(u16::from_be_bytes([smf0[10], smf0[11]]), 1); // 1 track
        assert_eq!(&smf0[14..18], b"MTrk");
        assert!(smf0.len() > 64);

        let smf1 = render_midi_bytes(&params, 120.0, 2, MidiExportScope::AllMultiTrack);
        assert_eq!(&smf1[0..4], b"MThd");
        assert_eq!(u16::from_be_bytes([smf1[8], smf1[9]]), 1); // Format 1
        assert!(u16::from_be_bytes([smf1[10], smf1[11]]) >= 2); // Tempo track + at least 1 note track
    }

    #[test]
    fn midi_export_selected_lanes_only_emits_chosen_tracks() {
        use crate::state::{StepData, StepState};

        let params = PolySickParams::default();
        // Clear all steps first
        for lane in 0..NUM_LANES {
            for s in 0..32 {
                params.seq_state.store_step(lane, s, StepData::DEFAULT);
            }
        }
        // Enable step 0 on Track 1 (note 36), Track 2 (note 38), Track 3 (note 42)
        let mut on = StepData::DEFAULT;
        on.state = StepState::On;
        params.seq_state.store_step(0, 0, on);
        params.seq_state.store_step(1, 0, on);
        params.seq_state.store_step(2, 0, on);

        let has_note_on = |smf: &[u8], note: u8| -> bool {
            smf.windows(3)
                .any(|w| (w[0] & 0xF0) == 0x90 && w[1] == note && w[2] > 0)
        };

        // Multi-track selection: Track 1 + Track 3 only
        let mut mask = [false; NUM_LANES];
        mask[0] = true;
        mask[2] = true;
        assert_eq!(format_lane_mask_tag(&mask), "T1-3");

        let merged = render_midi_bytes(&params, 120.0, 1, MidiExportScope::SelectedLanesMerged(mask));
        assert!(has_note_on(&merged, 36), "Track 1 (36) should be exported");
        assert!(!has_note_on(&merged, 38), "Track 2 (38) must NOT be exported");
        assert!(has_note_on(&merged, 42), "Track 3 (42) should be exported");

        // Single-track selection: Track 2 only
        let mut single = [false; NUM_LANES];
        single[1] = true;
        assert_eq!(format_lane_mask_tag(&single), "T2");

        let single_bytes =
            render_midi_bytes(&params, 120.0, 1, MidiExportScope::SelectedLanesMerged(single));
        assert!(!has_note_on(&single_bytes, 36));
        assert!(has_note_on(&single_bytes, 38));
        assert!(!has_note_on(&single_bytes, 42));

        // All tracks tag
        assert_eq!(format_lane_mask_tag(&[true; NUM_LANES]), "All");
        assert_eq!(format_lane_mask_tag(&[false; NUM_LANES]), "None");
    }
}
