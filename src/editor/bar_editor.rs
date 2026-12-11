use std::sync::atomic::Ordering;

use nih_plug_egui::egui;

use crate::editor::{EditorState, EditorTab, CELL_INACTIVE, LANE_COLORS, TEXT_MUTED};
use crate::engine::scale::compute_midi_note;
use crate::params::{midi_note_name, LaneVoiceMode, PolySickParams};
use crate::state::{CcStepData, StepData, StepState, TrigCondition, UiFeedbackState, MAX_STEPS};

pub fn draw_bar_editor(
    ui: &mut egui::Ui,
    params: &PolySickParams,
    feedback: &UiFeedbackState,
    state: &mut EditorState,
) {
    let lane = state.selected_lane;
    let lp = &params.lanes[lane];
    let accent = LANE_COLORS[lane];

    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!("Track {} Editor", lane + 1))
                .strong()
                .color(accent),
        );
        ui.separator();

        for &(tab, label) in &[
            (EditorTab::Velocity, "Velocity"),
            (EditorTab::Pitch, "Pitch"),
            (EditorTab::Gate, "Gate %"),
            (EditorTab::ProbCond, "Prob/Cond"),
            (EditorTab::Ratchet, "Ratchet"),
            (EditorTab::CcMod, "CC Mod"),
        ] {
            if ui.selectable_label(state.active_tab == tab, label).clicked() {
                state.active_tab = tab;
            }
        }
    });

    ui.add_space(4.0);

    let avail = ui.available_size();
    let canvas_size = egui::vec2(avail.x.max(200.0), (avail.y - 22.0).max(60.0));
    let (rect, resp) = ui.allocate_exact_size(canvas_size, egui::Sense::click_and_drag());
    let cell_w = rect.width() / MAX_STEPS as f32;

    if !ui.input(|i| i.pointer.primary_down()) {
        state.bar_drag_prev = None;
    }

    // Handle pointer interaction with fast-mouse linear interpolation across columns
    if let Some(pos) = resp.interact_pointer_pos() {
        let col = (((pos.x - rect.left()) / cell_w).floor() as isize)
            .clamp(0, (MAX_STEPS - 1) as isize) as usize;
        let norm_y = (1.0 - (pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);

        if resp.secondary_clicked() || resp.double_clicked() {
            reset_bar_value(params, lane, col, state.active_tab);
        } else if resp.clicked() || resp.dragged() {
            let shift = ui.input(|i| i.modifiers.shift);
            if state.active_tab == EditorTab::ProbCond && shift && resp.clicked() {
                // Cycle TrigCondition on Shift+Click
                let mut d = params.seq_state.load_step(lane, col);
                let cur_idx = TrigCondition::ALL
                    .iter()
                    .position(|&c| c == d.trig_cond)
                    .unwrap_or(0);
                d.trig_cond = TrigCondition::ALL[(cur_idx + 1) % TrigCondition::ALL.len()];
                params.seq_state.store_step(lane, col, d);
            } else if let Some((prev_col, prev_y)) = state.bar_drag_prev {
                let steps = prev_col.abs_diff(col);
                if steps <= 1 {
                    apply_bar_value(params, lane, col, state.active_tab, norm_y, shift);
                } else {
                    for i in 0..=steps {
                        let t = i as f32 / steps as f32;
                        let interp_col = if col > prev_col {
                            prev_col + i
                        } else {
                            prev_col - i
                        };
                        let interp_y = prev_y + (norm_y - prev_y) * t;
                        apply_bar_value(params, lane, interp_col, state.active_tab, interp_y, shift);
                    }
                }
                state.bar_drag_prev = Some((col, norm_y));
            } else {
                apply_bar_value(params, lane, col, state.active_tab, norm_y, shift);
                state.bar_drag_prev = Some((col, norm_y));
            }
        }
    }

    // Paint background & bars
    let painter = ui.painter();
    painter.rect_filled(rect, egui::CornerRadius::same(3), egui::Color32::from_rgb(16, 18, 22));

    let s_start = if state.active_tab == EditorTab::CcMod {
        (lp.cc_start_step.value().min(lp.cc_end_step.value()) - 1) as usize
    } else {
        (lp.start_step.value().min(lp.end_step.value()) - 1) as usize
    };
    let s_end = if state.active_tab == EditorTab::CcMod {
        (lp.cc_start_step.value().max(lp.cc_end_step.value()) - 1) as usize
    } else {
        (lp.start_step.value().max(lp.end_step.value()) - 1) as usize
    };

    let playhead = if state.active_tab == EditorTab::CcMod {
        feedback.active_cc_step[lane].load(Ordering::Relaxed)
    } else {
        feedback.active_step[lane].load(Ordering::Relaxed)
    };

    // Center zero line for Pitch tab
    if state.active_tab == EditorTab::Pitch {
        let mid_y = rect.center().y;
        painter.line_segment(
            [egui::pos2(rect.left(), mid_y), egui::pos2(rect.right(), mid_y)],
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(70, 76, 88)),
        );
    }

    for s in 0..MAX_STEPS {
        let x0 = rect.left() + s as f32 * cell_w + 1.0;
        let x1 = rect.left() + (s + 1) as f32 * cell_w - 1.0;
        let in_win = s >= s_start && s <= s_end;
        let step = params.seq_state.load_step(lane, s);

        let col_bg = if s % 4 == 0 {
            egui::Color32::from_rgb(24, 27, 34)
        } else {
            egui::Color32::from_rgb(18, 21, 27)
        };
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(x0, rect.top()), egui::pos2(x1, rect.bottom())),
            egui::CornerRadius::ZERO,
            col_bg,
        );

        let active_alpha = if in_win && (state.active_tab == EditorTab::CcMod || step.state != StepState::Off) {
            1.0
        } else if in_win {
            0.35
        } else {
            0.15
        };
        let bar_color = scale_color(accent, active_alpha);

        match state.active_tab {
            EditorTab::Velocity => {
                let h = (step.velocity as f32 / 127.0) * rect.height();
                let bar = egui::Rect::from_min_max(
                    egui::pos2(x0, rect.bottom() - h),
                    egui::pos2(x1, rect.bottom()),
                );
                painter.rect_filled(bar, egui::CornerRadius::same(1), bar_color);
            }
            EditorTab::Pitch => {
                let mid_y = rect.center().y;
                let norm = (step.pitch_offset as f32 / 14.0).clamp(-1.0, 1.0);
                let y = mid_y - norm * (rect.height() * 0.48);
                let bar = egui::Rect::from_min_max(
                    egui::pos2(x0, y.min(mid_y)),
                    egui::pos2(x1, y.max(mid_y)),
                );
                painter.rect_filled(bar, egui::CornerRadius::same(1), bar_color);
            }
            EditorTab::Gate => {
                let h = (step.gate_pct as f32 / 100.0) * rect.height();
                let bar = egui::Rect::from_min_max(
                    egui::pos2(x0, rect.bottom() - h),
                    egui::pos2(x1, rect.bottom()),
                );
                painter.rect_filled(bar, egui::CornerRadius::same(1), bar_color);
            }
            EditorTab::ProbCond => {
                let h = (step.probability as f32 / 100.0) * rect.height();
                let bar = egui::Rect::from_min_max(
                    egui::pos2(x0, rect.bottom() - h),
                    egui::pos2(x1, rect.bottom()),
                );
                painter.rect_filled(bar, egui::CornerRadius::same(1), bar_color);
                if step.trig_cond != TrigCondition::Probability {
                    painter.text(
                        egui::pos2((x0 + x1) * 0.5, rect.top() + 10.0),
                        egui::Align2::CENTER_CENTER,
                        step.trig_cond.label(),
                        egui::FontId::monospace(8.0),
                        egui::Color32::WHITE,
                    );
                }
            }
            EditorTab::Ratchet => {
                let count = step.ratchet_count.clamp(1, 4) as usize;
                let seg_h = rect.height() / 4.0;
                for r in 0..count {
                    let y1 = rect.bottom() - r as f32 * seg_h - 2.0;
                    let y0 = y1 - seg_h + 4.0;
                    painter.rect_filled(
                        egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1)),
                        egui::CornerRadius::same(1),
                        bar_color,
                    );
                }
            }
            EditorTab::CcMod => {
                let cc = params.seq_state.load_cc_step(lane, s);
                let h = (cc.value as f32 / 127.0) * rect.height();
                let bar = egui::Rect::from_min_max(
                    egui::pos2(x0, rect.bottom() - h),
                    egui::pos2(x1, rect.bottom()),
                );
                painter.rect_filled(bar, egui::CornerRadius::same(1), bar_color);
            }
        }

        if playhead as usize == s {
            painter.rect_stroke(
                egui::Rect::from_min_max(egui::pos2(x0, rect.top()), egui::pos2(x1, rect.bottom())),
                egui::CornerRadius::ZERO,
                egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
                egui::StrokeKind::Inside,
            );
        }
    }

    // Hover value / note readout
    let hint = if let Some(pos) = resp.hover_pos() {
        let col = (((pos.x - rect.left()) / cell_w).floor() as isize)
            .clamp(0, (MAX_STEPS - 1) as isize) as usize;
        let step = params.seq_state.load_step(lane, col);
        match state.active_tab {
            EditorTab::Velocity => format!("Step {}: Vel = {}", col + 1, step.velocity),
            EditorTab::Pitch => {
                let note = compute_midi_note(
                    lp.voice_mode.value(),
                    lp.root_note.value() as u8,
                    step.pitch_offset,
                    params.root_key.value(),
                    params.scale.value(),
                    params.scale_mode.value(),
                );
                let mode_note = if lp.voice_mode.value() == LaneVoiceMode::Drum {
                    " (Drum mode ignores pitch)"
                } else {
                    ""
                };
                format!(
                    "Step {}: Offset {:+} -> {}{}",
                    col + 1,
                    step.pitch_offset,
                    midi_note_name(note as i32),
                    mode_note
                )
            }
            EditorTab::Gate => format!("Step {}: Gate = {}%", col + 1, step.gate_pct),
            EditorTab::ProbCond => format!(
                "Step {}: Prob {}% | Cond {} (Shift+Click to cycle)",
                col + 1,
                step.probability,
                step.trig_cond.label()
            ),
            EditorTab::Ratchet => format!(
                "Step {}: Ratchet x{} | Decay {:+}% (Shift+Drag for decay)",
                col + 1,
                step.ratchet_count,
                step.ratchet_decay
            ),
            EditorTab::CcMod => {
                let cc = params.seq_state.load_cc_step(lane, col);
                format!(
                    "CC Step {}: Val = {} | Rand = ±{}",
                    col + 1,
                    cc.value,
                    cc.rand_depth
                )
            }
        }
    } else {
        "Drag to paint | Right-Click or Double-Click to reset".to_string()
    };

    ui.label(egui::RichText::new(hint).monospace().size(11.0).color(TEXT_MUTED));
    let _ = CELL_INACTIVE;
}

fn apply_bar_value(
    params: &PolySickParams,
    lane: usize,
    col: usize,
    tab: EditorTab,
    norm_y: f32,
    shift: bool,
) {
    if tab == EditorTab::CcMod {
        let mut cc = params.seq_state.load_cc_step(lane, col);
        if shift {
            cc.rand_depth = (norm_y * 127.0).round().clamp(0.0, 127.0) as u8;
        } else {
            cc.value = (norm_y * 127.0).round().clamp(0.0, 127.0) as u8;
        }
        params.seq_state.store_cc_step(lane, col, cc);
        return;
    }

    let mut d = params.seq_state.load_step(lane, col);
    match tab {
        EditorTab::Velocity => {
            d.velocity = (1.0 + norm_y * 126.0).round().clamp(1.0, 127.0) as u8;
        }
        EditorTab::Pitch => {
            d.pitch_offset = ((norm_y * 2.0 - 1.0) * 14.0).round().clamp(-14.0, 14.0) as i8;
        }
        EditorTab::Gate => {
            d.gate_pct = (10.0 + norm_y * 90.0).round().clamp(10.0, 100.0) as u8;
        }
        EditorTab::ProbCond => {
            d.probability = (norm_y * 100.0).round().clamp(0.0, 100.0) as u8;
        }
        EditorTab::Ratchet => {
            if shift {
                d.ratchet_decay = ((norm_y * 2.0 - 1.0) * 100.0).round().clamp(-100.0, 100.0) as i8;
            } else {
                d.ratchet_count = (1.0 + norm_y * 3.0).round().clamp(1.0, 4.0) as u8;
            }
        }
        EditorTab::CcMod => {}
    }
    params.seq_state.store_step(lane, col, d);
}

fn reset_bar_value(params: &PolySickParams, lane: usize, col: usize, tab: EditorTab) {
    if tab == EditorTab::CcMod {
        params.seq_state.store_cc_step(lane, col, CcStepData::DEFAULT);
        return;
    }
    let mut d = params.seq_state.load_step(lane, col);
    match tab {
        EditorTab::Velocity => d.velocity = StepData::DEFAULT.velocity,
        EditorTab::Pitch => d.pitch_offset = StepData::DEFAULT.pitch_offset,
        EditorTab::Gate => d.gate_pct = StepData::DEFAULT.gate_pct,
        EditorTab::ProbCond => {
            d.probability = StepData::DEFAULT.probability;
            d.trig_cond = StepData::DEFAULT.trig_cond;
        }
        EditorTab::Ratchet => {
            d.ratchet_count = StepData::DEFAULT.ratchet_count;
            d.ratchet_decay = StepData::DEFAULT.ratchet_decay;
        }
        EditorTab::CcMod => {}
    }
    params.seq_state.store_step(lane, col, d);
}

fn scale_color(c: egui::Color32, factor: f32) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(
        (c.r() as f32 * factor).clamp(0.0, 255.0) as u8,
        (c.g() as f32 * factor).clamp(0.0, 255.0) as u8,
        (c.b() as f32 * factor).clamp(0.0, 255.0) as u8,
        c.a(),
    )
}
