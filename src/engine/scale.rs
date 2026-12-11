use crate::params::{LaneVoiceMode, MusicalScale, RootKey, ScaleQuantizeMode};

pub fn scale_intervals(scale: MusicalScale) -> &'static [u8] {
    match scale {
        MusicalScale::Chromatic => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
        MusicalScale::Major => &[0, 2, 4, 5, 7, 9, 11],
        MusicalScale::NaturalMinor => &[0, 2, 3, 5, 7, 8, 10],
        MusicalScale::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
        MusicalScale::Dorian => &[0, 2, 3, 5, 7, 9, 10],
        MusicalScale::Phrygian => &[0, 1, 3, 5, 7, 8, 10],
        MusicalScale::Lydian => &[0, 2, 4, 6, 7, 9, 11],
        MusicalScale::Mixolydian => &[0, 2, 4, 5, 7, 9, 10],
        MusicalScale::Locrian => &[0, 1, 3, 5, 6, 8, 10],
        MusicalScale::MinorPentatonic => &[0, 3, 5, 7, 10],
        MusicalScale::MajorPentatonic => &[0, 2, 4, 7, 9],
        MusicalScale::Hirajoshi => &[0, 2, 3, 7, 8],
        MusicalScale::InSen => &[0, 1, 5, 7, 10],
        MusicalScale::WholeTone => &[0, 2, 4, 6, 8, 10],
        MusicalScale::Diminished => &[0, 1, 3, 4, 6, 7, 9, 10],
    }
}

/// Computes the final quantized MIDI note number (0..=127)
#[inline]
pub fn compute_midi_note(
    voice_mode: LaneVoiceMode,
    root_note: u8,
    pitch_offset: i8,
    root_key: RootKey,
    scale: MusicalScale,
    quantize_mode: ScaleQuantizeMode,
) -> u8 {
    if voice_mode == LaneVoiceMode::Drum {
        return root_note.min(127);
    }

    if scale == MusicalScale::Chromatic {
        return (root_note as i32 + pitch_offset as i32).clamp(0, 127) as u8;
    }

    let intervals = scale_intervals(scale);
    let m = intervals.len() as i32;
    let key = root_key.semitone() as i32;

    match quantize_mode {
        ScaleQuantizeMode::Degree => {
            // Normalize lane.root_note to nearest floor scale degree relative to root_key
            let rel = root_note as i32 - key;
            let base_oct = rel.div_euclid(12);
            let rem = rel.rem_euclid(12) as u8;

            let mut base_deg: i32 = 0;
            for (idx, &iv) in intervals.iter().enumerate() {
                if iv <= rem {
                    base_deg = idx as i32;
                } else {
                    break;
                }
            }

            let total_deg = base_deg + pitch_offset as i32;
            let oct_shift = total_deg.div_euclid(m);
            let deg_idx = total_deg.rem_euclid(m) as usize;

            let final_note = key + (base_oct + oct_shift) * 12 + intervals[deg_idx] as i32;
            final_note.clamp(0, 127) as u8
        }
        ScaleQuantizeMode::SemitoneSnap => {
            let raw = root_note as i32 + pitch_offset as i32;
            let rel = raw - key;
            let oct = rel.div_euclid(12);
            let rem = rel.rem_euclid(12) as u8;

            let mut snapped_iv = intervals[0];
            for &iv in intervals {
                if iv <= rem {
                    snapped_iv = iv;
                } else {
                    break;
                }
            }

            let final_note = key + oct * 12 + snapped_iv as i32;
            final_note.clamp(0, 127) as u8
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drum_mode_ignores_pitch_and_scale() {
        let note = compute_midi_note(
            LaneVoiceMode::Drum,
            36,
            7,
            RootKey::D,
            MusicalScale::Hirajoshi,
            ScaleQuantizeMode::Degree,
        );
        assert_eq!(note, 36);
    }

    #[test]
    fn degree_mode_hirajoshi_octave_wrap() {
        // C3 = 60, Hirajoshi has 5 notes: [0, 2, 3, 7, 8] -> +5 degrees = +12 semitones = 72
        let note = compute_midi_note(
            LaneVoiceMode::Synth,
            60,
            5,
            RootKey::C,
            MusicalScale::Hirajoshi,
            ScaleQuantizeMode::Degree,
        );
        assert_eq!(note, 72);

        // +2 degrees in Hirajoshi = +3 semitones = 63 (D#3)
        let third = compute_midi_note(
            LaneVoiceMode::Synth,
            60,
            2,
            RootKey::C,
            MusicalScale::Hirajoshi,
            ScaleQuantizeMode::Degree,
        );
        assert_eq!(third, 63);
    }

    #[test]
    fn semitone_snap_floor() {
        // C Major: [0, 2, 4, 5, 7, 9, 11]. C3 + 1 semitone (C#3 = 61) snaps down to C3 (60)
        let note = compute_midi_note(
            LaneVoiceMode::Synth,
            60,
            1,
            RootKey::C,
            MusicalScale::Major,
            ScaleQuantizeMode::SemitoneSnap,
        );
        assert_eq!(note, 60);
    }
}
