use std::sync::atomic::Ordering;

use nih_plug::prelude::*;
use nih_plug_egui::egui;

use crate::editor::kb::{self, EnumComboSpec};
use crate::editor::{set_param, EditorState, LaneClipboard, LANE_COLORS, TEXT_MUTED};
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

        draw_transport_status(ui, feedback);
        ui.separator();

        draw_global_controls(ui, params, setter, state);
        ui.separator();

        draw_fill_button(ui, params, setter);
        ui.separator();

        draw_lane_utilities(ui, params, feedback, state);
        ui.separator();

        draw_midi_export_menu(ui, params, feedback, state);
    });
}

fn draw_transport_status(ui: &mut egui::Ui, feedback: &UiFeedbackState) {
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
    let beat_in_bar = beat.rem_euclid(4.0).floor() as i64 + 1;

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
}

fn draw_global_controls(
    ui: &mut egui::Ui,
    params: &PolySickParams,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    // Global Sync Reset
    ui.label(egui::RichText::new("Sync:").color(TEXT_MUTED));
    kb::combo_enum_param(
        ui,
        "global_sync_reset",
        EnumComboSpec {
            width: 72.0,
            options: SyncReset::ALL,
            wrap: false,
            label: SyncReset::label,
        },
        &params.sync_reset,
        setter,
        state,
    );

    // Root Key
    ui.label(egui::RichText::new("Key:").color(TEXT_MUTED));
    kb::combo_enum_param(
        ui,
        "global_root_key",
        EnumComboSpec {
            width: 46.0,
            options: RootKey::ALL,
            wrap: true,
            label: RootKey::label,
        },
        &params.root_key,
        setter,
        state,
    );

    // Scale
    kb::combo_enum_param(
        ui,
        "global_scale",
        EnumComboSpec {
            width: 120.0,
            options: MusicalScale::ALL,
            wrap: false,
            label: MusicalScale::label,
        },
        &params.scale,
        setter,
        state,
    );

    // Quantize Mode toggle (Deg / Snap)
    let qmode = params.scale_mode.value();
    let q_resp = ui
        .button(qmode.short_label())
        .on_hover_text("Pitch Offset Mode: Degree / Semitone Snap");
    if q_resp.clicked() {
        set_param(setter, &params.scale_mode, qmode.toggled());
    }
    kb::handle_enum_arrows(
        ui,
        &q_resp,
        ScaleQuantizeMode::ALL,
        true,
        &params.scale_mode,
        setter,
        state,
    );
}

fn draw_fill_button(ui: &mut egui::Ui, params: &PolySickParams, setter: &ParamSetter) {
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
        set_param(setter, &params.global_fill, !fill_on);
    }
}

fn draw_lane_utilities(
    ui: &mut egui::Ui,
    params: &PolySickParams,
    feedback: &UiFeedbackState,
    state: &mut EditorState,
) {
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
}

fn draw_midi_export_menu(
    ui: &mut egui::Ui,
    params: &PolySickParams,
    feedback: &UiFeedbackState,
    state: &mut EditorState,
) {
    let sel = state.selected_lane;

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
                    for (i, slot) in state.export_lanes.iter_mut().enumerate() {
                        *slot = snap.lane_audible(i);
                    }
                }
                if ui.small_button("None").clicked() {
                    state.export_lanes = [false; NUM_LANES];
                }
            });

            // Per-track multi-select toggles (T1..T8)
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for (i, &accent) in LANE_COLORS.iter().enumerate() {
                    let on = state.export_lanes[i];
                    let btn = egui::Button::new(
                        egui::RichText::new(format!("T{}", i + 1))
                            .monospace()
                            .size(10.5)
                            .color(if on { egui::Color32::BLACK } else { TEXT_MUTED }),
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
                run_midi_export(
                    params,
                    feedback,
                    state,
                    MidiExportScope::SelectedLanesMerged(state.export_lanes),
                );
                ui.close_menu();
            }

            let multi_label = format!("Export Multi-Ch [{mask_tag}] (.mid, Format 1)");
            if ui
                .add_enabled(sel_count > 0, egui::Button::new(multi_label))
                .clicked()
            {
                run_midi_export(
                    params,
                    feedback,
                    state,
                    MidiExportScope::SelectedLanesMultiTrack(state.export_lanes),
                );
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
}

fn run_midi_export(
    params: &PolySickParams,
    feedback: &UiFeedbackState,
    state: &mut EditorState,
    scope: MidiExportScope,
) {
    state.export_status = Some(
        match export_midi_to_disk(params, feedback, state.export_bars, scope) {
            Ok(p) => format!(
                "Saved: {}",
                p.file_name().unwrap_or_default().to_string_lossy()
            ),
            Err(e) => e,
        },
    );
}
