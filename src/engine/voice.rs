use crate::engine::transport::{FixedEventBuffer, MidiOutEvent};

pub const MAX_PENDING_RATCHETS: usize = 8;

#[derive(Clone, Copy, Debug)]
pub struct ActiveVoice {
    pub channel: u8,
    pub note: u8,
    pub off_sample_abs: u64,
    pub tied_hold: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct PendingRatchet {
    pub active: bool,
    pub trigger_sample_abs: u64,
    pub gate_samples: u64,
    pub channel: u8,
    pub note: u8,
    pub velocity: u8,
}

impl PendingRatchet {
    pub const EMPTY: Self = Self {
        active: false,
        trigger_sample_abs: 0,
        gate_samples: 0,
        channel: 0,
        note: 0,
        velocity: 100,
    };
}

/// Manages single-lane monophonic voice state, Overlap Legato (TIE), and pending ratchets
#[derive(Clone, Copy, Debug)]
pub struct LaneVoiceManager {
    pub active_voice: Option<ActiveVoice>,
    pub ratchets: [PendingRatchet; MAX_PENDING_RATCHETS],
}

impl Default for LaneVoiceManager {
    fn default() -> Self {
        Self {
            active_voice: None,
            ratchets: [PendingRatchet::EMPTY; MAX_PENDING_RATCHETS],
        }
    }
}

/// Parameters for triggering a monophonic note or tie on a lane voice.
#[derive(Clone, Copy, Debug)]
pub struct VoiceTrigger {
    pub timing: u32,
    pub channel: u8,
    pub note: u8,
    pub velocity: u8,
    pub gate_samples: u64,
    pub tied_hold: bool,
}

impl LaneVoiceManager {
    /// Immediately flushes any active note with NoteOff at `timing` and clears all pending ratchets.
    pub fn flush_all(&mut self, timing: u32, out: &mut FixedEventBuffer) {
        if let Some(voice) = self.active_voice.take() {
            out.push(MidiOutEvent::NoteOff {
                timing,
                channel: voice.channel,
                note: voice.note,
            });
        }
        self.clear_ratchets();
    }

    pub fn clear_ratchets(&mut self) {
        for r in &mut self.ratchets {
            r.active = false;
        }
    }

    pub fn push_ratchet(&mut self, item: PendingRatchet) {
        for slot in &mut self.ratchets {
            if !slot.active {
                *slot = item;
                return;
            }
        }
    }

    /// Emits scheduled NoteOff if it expires strictly before `limit_sample_abs` (or <= if inclusive)
    pub fn process_expired_note_off(
        &mut self,
        block_start_abs: u64,
        up_to_sample_abs: u64,
        inclusive: bool,
        out: &mut FixedEventBuffer,
    ) {
        if let Some(voice) = self.active_voice {
            let expired = if inclusive {
                voice.off_sample_abs <= up_to_sample_abs
            } else {
                voice.off_sample_abs < up_to_sample_abs
            };
            if expired {
                let timing = voice.off_sample_abs.saturating_sub(block_start_abs) as u32;
                out.push(MidiOutEvent::NoteOff {
                    timing,
                    channel: voice.channel,
                    note: voice.note,
                });
                self.active_voice = None;
            }
        }
    }

    /// Triggers a normal ON note (or ratchet hit): sends NoteOff for any held voice first, then NoteOn.
    pub fn trigger_on(
        &mut self,
        block_start_abs: u64,
        trig: VoiceTrigger,
        out: &mut FixedEventBuffer,
    ) {
        // Expire any earlier NoteOff before this onset
        let onset_abs = block_start_abs + trig.timing as u64;
        self.process_expired_note_off(block_start_abs, onset_abs, true, out);

        // If a voice is still held, cleanly terminate it right before retriggering
        if let Some(prev) = self.active_voice.take() {
            out.push(MidiOutEvent::NoteOff {
                timing: trig.timing,
                channel: prev.channel,
                note: prev.note,
            });
        }

        out.push(MidiOutEvent::NoteOn {
            timing: trig.timing,
            channel: trig.channel,
            note: trig.note,
            velocity: trig.velocity.clamp(1, 127),
        });

        self.active_voice = Some(ActiveVoice {
            channel: trig.channel,
            note: trig.note,
            off_sample_abs: onset_abs + trig.gate_samples.max(1),
            tied_hold: trig.tied_hold,
        });
    }

    /// Handles a TIE step:
    /// - If no active voice is held: stays silent.
    /// - If same note & channel: extends gate seamlessly without NoteOff/NoteOn.
    /// - If different note (or channel): Overlap Legato — sends NoteOn(new) FIRST, then NoteOff(old) at identical timing!
    pub fn trigger_tie(
        &mut self,
        block_start_abs: u64,
        trig: VoiceTrigger,
        out: &mut FixedEventBuffer,
    ) {
        let onset_abs = block_start_abs + trig.timing as u64;
        let Some(prev) = self.active_voice else {
            return;
        };

        // If the previous note already ended strictly BEFORE this step boundary (and wasn't held for tie),
        // emit its NoteOff and do not tie from silence.
        if !prev.tied_hold && prev.off_sample_abs < onset_abs {
            let off_timing = prev.off_sample_abs.saturating_sub(block_start_abs) as u32;
            out.push(MidiOutEvent::NoteOff {
                timing: off_timing,
                channel: prev.channel,
                note: prev.note,
            });
            self.active_voice = None;
            return;
        }

        if prev.channel == trig.channel && prev.note == trig.note {
            // Same pitch tie: extend gate seamlessly
            self.active_voice = Some(ActiveVoice {
                channel: trig.channel,
                note: trig.note,
                off_sample_abs: onset_abs + trig.gate_samples.max(1),
                tied_hold: trig.tied_hold,
            });
        } else {
            // Different pitch legato slide: NoteOn(new) BEFORE NoteOff(old) at the exact same sample offset!
            out.push(MidiOutEvent::NoteOn {
                timing: trig.timing,
                channel: trig.channel,
                note: trig.note,
                velocity: trig.velocity.clamp(1, 127),
            });
            out.push(MidiOutEvent::NoteOff {
                timing: trig.timing,
                channel: prev.channel,
                note: prev.note,
            });
            self.active_voice = Some(ActiveVoice {
                channel: trig.channel,
                note: trig.note,
                off_sample_abs: onset_abs + trig.gate_samples.max(1),
                tied_hold: trig.tied_hold,
            });
        }
    }

    #[inline]
    pub fn is_gate_active_at(&self, sample_abs: u64) -> bool {
        if let Some(v) = self.active_voice {
            sample_abs < v.off_sample_abs
        } else {
            false
        }
    }
}
