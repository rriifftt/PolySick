use std::sync::atomic::Ordering;

use nih_plug::prelude::*;
use nih_plug_egui::egui;

use crate::editor::{kb, EditorState, LaneClipboard, LANE_COLORS, TEXT_MUTED};
use crate::engine::prng::Xoshiro128PlusPlus;
use crate::engine::transport::EngineParamsSnapshot;
use crate::midi_export::{
    export_midi_to_disk, format_lane_mask_tag, open_export_folder, MidiExportScope,
};
use crate::params::{MusicalScale, PolySickParams, RootKey, ScaleQuantizeMode, SyncReset};
use crate::state::{StepData, StepState, UiFeedbackState, MAX_STEPS, NUM_LANES};

pub fn draw_top_bar(
    ui: &mut egui::Ui,
    params: &PolySickParams,
    feedback: &UiFeedbackState,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;

        // Logo
        ui.label(
            egui::RichText::new("POLYSICK")
                .strong()
                .size(16.0)
                .color(egui::Color32::WHITE),
        );

        // Transport LED & BPM / Beat
        let playing = feedback.is_playing.load(Ordering::Relaxed);
        let bpm = feedback.current_bpm_x100.load(Ordering::Relaxed) as f32 / 100.0;
        let beat = f64::from_bits(feedback.current_beat_bits.load(Ordering::Relaxed));
        let bar = (beat / 4.0).floor() as i64 + 1;
        let beat_in_bar = (beat.rem_euclid(4.0)).floor() as i64 + 1;

        let led_color = if playing {
            egui::Color32::from_rgb(70, 220, 120)
        } else {
            egui::Color32::from_rgb(90, 95, 105)
        };
        ui.label(egui::RichText::new("●").color(led_color).size(14.0));
        ui.label(
            egui::RichText::new(format!("{bpm:5.1} BPM | {bar}.{beat_in_bar}"))
                .monospace()
                .color(TEXT_MUTED),
        );

        ui.separator();

        // Global Sync Reset
        ui.label(egui::RichText::new("Sync:").color(TEXT_MUTED));
        let cur_sync = params.sync_reset.value();
        let sync_combo = egui::ComboBox::from_id_salt("global_sync_reset")
            .width(72.0)
            .selected_text(format!("{cur_sync:?}"))
            .show_ui(ui, |ui| {
                for &opt in ALL_SYNCS {
                    let label = match opt {
                        SyncReset::Free => "Free",
                        SyncReset::Bars1 => "1 Bar",
                        SyncReset::Bars2 => "2 Bars",
                        SyncReset::Bars4 => "4 Bars",
                        SyncReset::Bars8 => "8 Bars",
                        SyncReset::Bars16 => "16 Bars",
                    };
                    if ui.selectable_label(cur_sync == opt, label).clicked() {
                        setter.begin_set_parameter(&params.sync_reset);
                        setter.set_parameter(&params.sync_reset, opt);
                        setter.end_set_parameter(&params.sync_reset);
                    }
                }
            });
        kb::handle_enum_arrows(
            ui,
            &sync_combo.response,
            ALL_SYNCS,
            false,
            &params.sync_reset,
            setter,
            state,
        );

        // Root Key
        ui.label(egui::RichText::new("Key:").color(TEXT_MUTED));
        let cur_key = params.root_key.value();
        let key_combo = egui::ComboBox::from_id_salt("global_root_key")
            .width(46.0)
            .selected_text(key_label(cur_key))
            .show_ui(ui, |ui| {
                for &k in ALL_KEYS {
                    if ui.selectable_label(cur_key == k, key_label(k)).clicked() {
                        setter.begin_set_parameter(&params.root_key);
                        setter.set_parameter(&params.root_key, k);
                        setter.end_set_parameter(&params.root_key);
                    }
                }
            });
        kb::handle_enum_arrows(
            ui,
            &key_combo.response,
            ALL_KEYS,
            true,
            &params.root_key,
            setter,
            state,
        );

        // Scale
        let cur_scale = params.scale.value();
        let scale_combo = egui::ComboBox::from_id_salt("global_scale")
            .width(120.0)
            .selected_text(format!("{cur_scale:?}"))
            .show_ui(ui, |ui| {
                for &sc in ALL_SCALES {
                    if ui
                        .selectable_label(cur_scale == sc, format!("{sc:?}"))
                        .clicked()
                    {
                        setter.begin_set_parameter(&params.scale);
                        setter.set_parameter(&params.scale, sc);
                        setter.end_set_parameter(&params.scale);
                    }
                }
            });
        kb::handle_enum_arrows(
            ui,
            &scale_combo.response,
            ALL_SCALES,
            false,
            &params.scale,
            setter,
            state,
        );

        // Quantize Mode toggle (Deg / Snap)
        let qmode = params.scale_mode.value();
        let qlabel = match qmode {
            ScaleQuantizeMode::Degree => "Deg",
            ScaleQuantizeMode::SemitoneSnap => "Snap",
        };
        let q_resp = ui
            .button(qlabel)
            .on_hover_text("Pitch Offset Mode: Degree / Semitone Snap");
        if q_resp.clicked() {
            let next = match qmode {
                ScaleQuantizeMode::Degree => ScaleQuantizeMode::SemitoneSnap,
                ScaleQuantizeMode::SemitoneSnap => ScaleQuantizeMode::Degree,
            };
            setter.begin_set_parameter(&params.scale_mode);
            setter.set_parameter(&params.scale_mode, next);
            setter.end_set_parameter(&params.scale_mode);
        }
        kb::handle_enum_arrows(
            ui,
            &q_resp,
            &[ScaleQuantizeMode::Degree, ScaleQuantizeMode::SemitoneSnap],
            true,
            &params.scale_mode,
            setter,
            state,
        );

        ui.separator();

        // Global FILL toggle button
        let fill_on = params.global_fill.value();
        let fill_btn = egui::Button::new(
            egui::RichText::new("FILL").strong().color(if fill_on {
                egui::Color32::BLACK
            } else {
                egui::Color32::WHITE
            }),
        )
        .fill(if fill_on {
            egui::Color32::from_rgb(255, 202, 58)
        } else {
            egui::Color32::from_rgb(55, 60, 72)
        });
        if ui.add(fill_btn).clicked() {
            setter.begin_set_parameter(&params.global_fill);
            setter.set_parameter(&params.global_fill, !fill_on);
            setter.end_set_parameter(&params.global_fill);
        }

        ui.separator();

        // Lane Utilities: Copy / Paste / Clear / Rand
        let sel = state.selected_lane;
        ui.label(
            egui::RichText::new(format!("T{}", sel + 1))
                .strong()
                .color(LANE_COLORS[sel]),
        );

        if ui.button("Copy").clicked() {
            let steps = std::array::from_fn(|s| params.seq_state.load_step(sel, s));
            let cc_steps = std::array::from_fn(|s| params.seq_state.load_cc_step(sel, s));
            state.clipboard = Some(LaneClipboard { steps, cc_steps });
        }
        if ui
            .add_enabled(state.clipboard.is_some(), egui::Button::new("Paste"))
            .clicked()
        {
            if let Some(ref clip) = state.clipboard {
                for s in 0..MAX_STEPS {
                    params.seq_state.store_step(sel, s, clip.steps[s]);
                    params.seq_state.store_cc_step(sel, s, clip.cc_steps[s]);
                }
            }
        }
        if ui.button("Clear").clicked() {
            for s in 0..MAX_STEPS {
                params.seq_state.store_step(sel, s, StepData::DEFAULT);
            }
        }
        if ui.button("Rand").clicked() {
            let seed = feedback.current_beat_bits.load(Ordering::Relaxed)
                ^ (sel as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ (feedback.trig_counter[sel].load(Ordering::Relaxed) as u64);
            let mut rng = Xoshiro128PlusPlus::from_seed(seed);
            for s in 0..MAX_STEPS {
                let mut d = params.seq_state.load_step(sel, s);
                d.state = if rng.chance_pct(40) {
                    StepState::On
                } else {
                    StepState::Off
                };
                d.velocity = 60 + rng.next_bounded(67) as u8;
                d.pitch_offset = rng.signed_range(7) as i8;
                params.seq_state.store_step(sel, s, d);
            }
        }

        ui.separator();

        // MIDI Export Menu (Ableton Live friendly: Single Track / Merged Drum Rack / Multi-Track Format 1)
        ui.menu_button(
            egui::RichText::new("Export MIDI")
                .strong()
                .color(egui::Color32::from_rgb(120, 220, 255)),
            |ui| {
                ui.horizontal(|ui| {
                    ui.label("Length:");
                    for &bars in &[1u32, 2, 4, 8, 16] {
                        if ui
                            .selectable_label(state.export_bars == bars, format!("{bars}B"))
                            .clicked()
                        {
                            state.export_bars = bars;
                        }
                    }
                });
                ui.separator();

                // Track selection presets (All / Single current / Audible / None)
                ui.horizontal(|ui| {
                    ui.label("Tracks:");
                    if ui.small_button("All").clicked() {
                        state.export_lanes = [true; NUM_LANES];
                    }
                    if ui.small_button(format!("Only T{}", sel + 1)).clicked() {
                        state.export_lanes = [false; NUM_LANES];
                        state.export_lanes[sel] = true;
                    }
                    if ui
                        .small_button("Audible")
                        .on_hover_text("Select currently unmuted / soloed tracks")
                        .clicked()
                    {
                        let snap = EngineParamsSnapshot::from_params(params);
                        for i in 0..NUM_LANES {
                            state.export_lanes[i] = snap.lane_audible(i);
                        }
                    }
                    if ui.small_button("None").clicked() {
                        state.export_lanes = [false; NUM_LANES];
                    }
                });

                // Per-track multi-select toggles (T1..T8)
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for i in 0..NUM_LANES {
                        let on = state.export_lanes[i];
                        let accent = LANE_COLORS[i];
                        let btn = egui::Button::new(
                            egui::RichText::new(format!("T{}", i + 1))
                                .monospace()
                                .size(10.5)
                                .color(if on {
                                    egui::Color32::BLACK
                                } else {
                                    TEXT_MUTED
                                }),
                        )
                        .min_size(egui::vec2(24.0, 20.0))
                        .fill(if on {
                            accent
                        } else {
                            egui::Color32::from_rgb(38, 43, 52)
                        });
                        if ui.add(btn).clicked() {
                            state.export_lanes[i] = !on;
                        }
                    }
                });

                let sel_count = state.export_lanes.iter().filter(|&&b| b).count();
                let mask_tag = format_lane_mask_tag(&state.export_lanes);
                ui.label(
                    egui::RichText::new(format!("Target: {mask_tag} ({sel_count}/{NUM_LANES})"))
                        .small()
                        .color(TEXT_MUTED),
                );

                ui.separator();

                let merged_label = if sel_count == 1 {
                    format!("Export {mask_tag} (.mid, 1 Clip)")
                } else {
                    format!("Export Merged [{mask_tag}] (.mid, 1 Clip)")
                };
                if ui
                    .add_enabled(sel_count > 0, egui::Button::new(merged_label))
                    .clicked()
                {
                    match export_midi_to_disk(
                        params,
                        feedback,
                        state.export_bars,
                        MidiExportScope::SelectedLanesMerged(state.export_lanes),
                    ) {
                        Ok(p) => {
                            state.export_status =
                                Some(format!("Saved: {}", p.file_name().unwrap_or_default().to_string_lossy()));
                        }
                        Err(e) => state.export_status = Some(e),
                    }
                    ui.close_menu();
                }

                let multi_label = format!("Export Multi-Ch [{mask_tag}] (.mid, Format 1)");
                if ui
                    .add_enabled(sel_count > 0, egui::Button::new(multi_label))
                    .clicked()
                {
                    match export_midi_to_disk(
                        params,
                        feedback,
                        state.export_bars,
                        MidiExportScope::SelectedLanesMultiTrack(state.export_lanes),
                    ) {
                        Ok(p) => {
                            state.export_status =
                                Some(format!("Saved: {}", p.file_name().unwrap_or_default().to_string_lossy()));
                        }
                        Err(e) => state.export_status = Some(e),
                    }
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Open Export Folder").clicked() {
                    open_export_folder();
                    ui.close_menu();
                }
                if let Some(ref msg) = state.export_status {
                    ui.label(egui::RichText::new(msg).small().color(TEXT_MUTED));
                }
            },
        );
    });
}

const ALL_SYNCS: &[SyncReset] = &[
    SyncReset::Free,
    SyncReset::Bars1,
    SyncReset::Bars2,
    SyncReset::Bars4,
    SyncReset::Bars8,
    SyncReset::Bars16,
];

const ALL_KEYS: &[RootKey] = &[
    RootKey::C,
    RootKey::Cs,
    RootKey::D,
    RootKey::Ds,
    RootKey::E,
    RootKey::F,
    RootKey::Fs,
    RootKey::G,
    RootKey::Gs,
    RootKey::A,
    RootKey::As,
    RootKey::B,
];

const ALL_SCALES: &[MusicalScale] = &[
    MusicalScale::Chromatic,
    MusicalScale::Major,
    MusicalScale::NaturalMinor,
    MusicalScale::HarmonicMinor,
    MusicalScale::Dorian,
    MusicalScale::Phrygian,
    MusicalScale::Lydian,
    MusicalScale::Mixolydian,
    MusicalScale::Locrian,
    MusicalScale::MinorPentatonic,
    MusicalScale::MajorPentatonic,
    MusicalScale::Hirajoshi,
    MusicalScale::InSen,
    MusicalScale::WholeTone,
    MusicalScale::Diminished,
];

fn key_label(k: RootKey) -> &'static str {
    match k {
        RootKey::C => "C",
        RootKey::Cs => "C#",
        RootKey::D => "D",
        RootKey::Ds => "D#",
        RootKey::E => "E",
        RootKey::F => "F",
        RootKey::Fs => "F#",
        RootKey::G => "G",
        RootKey::Gs => "G#",
        RootKey::A => "A",
        RootKey::As => "A#",
        RootKey::B => "B",
    }
}
