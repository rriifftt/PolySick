pub mod bar_editor;
pub mod inspector;
pub mod kb;
pub mod matrix;
pub mod top_bar;

use std::sync::Arc;

use nih_plug::prelude::*;
use nih_plug_egui::{create_egui_editor, egui};

use crate::params::PolySickParams;
use crate::state::{CcStepData, StepData, UiFeedbackState, MAX_STEPS, NUM_LANES};

pub const BG_BASE: egui::Color32 = egui::Color32::from_rgb(18, 20, 23);
pub const BG_PANEL: egui::Color32 = egui::Color32::from_rgb(26, 29, 35);
pub const CELL_INACTIVE: egui::Color32 = egui::Color32::from_rgb(37, 42, 52);
pub const TEXT_MUTED: egui::Color32 = egui::Color32::from_rgb(145, 154, 168);

pub const LANE_COLORS: [egui::Color32; NUM_LANES] = [
    egui::Color32::from_rgb(255, 89, 94),   // Track 1: Coral Red
    egui::Color32::from_rgb(255, 146, 76),  // Track 2: Amber Orange
    egui::Color32::from_rgb(255, 202, 58),  // Track 3: Golden Yellow
    egui::Color32::from_rgb(138, 201, 38),  // Track 4: Lime Green
    egui::Color32::from_rgb(54, 207, 201),  // Track 5: Mint Cyan
    egui::Color32::from_rgb(25, 130, 196),  // Track 6: Sky Blue
    egui::Color32::from_rgb(106, 76, 147),  // Track 7: Iris Purple
    egui::Color32::from_rgb(224, 86, 253),  // Track 8: Magenta Pink
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorTab {
    Velocity,
    Pitch,
    Gate,
    ProbCond,
    Ratchet,
    CcMod,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowDragEdge {
    Start,
    End,
}

pub struct LaneClipboard {
    pub steps: [StepData; MAX_STEPS],
    pub cc_steps: [CcStepData; MAX_STEPS],
}

pub struct EditorState {
    pub selected_lane: usize,
    pub selected_step: usize,
    pub active_tab: EditorTab,
    pub clipboard: Option<LaneClipboard>,
    pub drag_paint_target: Option<(usize, bool)>, // (lane_idx, paint_on)
    pub window_drag: Option<(usize, WindowDragEdge)>,
    pub bar_drag_prev: Option<(usize, f32)>,      // (prev_step, prev_norm_val)
    pub focused_param: Option<egui::Id>,
    pub hovered_param: Option<egui::Id>,
    pub next_hovered_param: Option<egui::Id>,
    pub last_trig_counts: [u32; NUM_LANES],
    pub trig_glow: [f32; NUM_LANES],
    pub export_bars: u32,
    pub export_lanes: [bool; NUM_LANES],
    pub export_status: Option<String>,
}

impl Default for EditorState {
    fn default() -> Self {
        Self {
            selected_lane: 0,
            selected_step: 0,
            active_tab: EditorTab::Velocity,
            clipboard: None,
            drag_paint_target: None,
            window_drag: None,
            bar_drag_prev: None,
            focused_param: None,
            hovered_param: None,
            next_hovered_param: None,
            last_trig_counts: [0; NUM_LANES],
            trig_glow: [0.0; NUM_LANES],
            export_bars: 4,
            export_lanes: [true; NUM_LANES],
            export_status: None,
        }
    }
}

/// Atomically sets a nih-plug parameter (begin -> set -> end).
#[inline]
pub fn set_param<P: Param>(setter: &ParamSetter, param: &P, value: P::Plain) {
    setter.begin_set_parameter(param);
    setter.set_parameter(param, value);
    setter.end_set_parameter(param);
}

/// Scales RGB channels of a color by `factor`, preserving alpha.
#[inline]
pub fn scale_color(c: egui::Color32, factor: f32) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(
        (c.r() as f32 * factor).clamp(0.0, 255.0) as u8,
        (c.g() as f32 * factor).clamp(0.0, 255.0) as u8,
        (c.b() as f32 * factor).clamp(0.0, 255.0) as u8,
        c.a(),
    )
}

pub fn create(
    params: Arc<PolySickParams>,
    feedback: Arc<UiFeedbackState>,
) -> Option<Box<dyn Editor>> {
    let egui_state = params.editor_state.clone();

    create_egui_editor(
        egui_state,
        EditorState::default(),
        |egui_ctx, _| {
            let mut visuals = egui::Visuals::dark();
            visuals.panel_fill = BG_BASE;
            visuals.window_fill = BG_PANEL;
            visuals.extreme_bg_color = egui::Color32::from_rgb(13, 15, 18);
            egui_ctx.set_visuals(visuals);
        },
        move |egui_ctx, setter, state| {
            // Rotate per-frame hover tracking for arrow-key priority (hover overrides focus)
            state.hovered_param = state.next_hovered_param.take();

            // Escape clears focused parameter when no popup or text input is active
            if !egui_ctx.wants_keyboard_input()
                && !egui_ctx.memory(|m| m.any_popup_open())
                && egui_ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                state.focused_param = None;
            }

            // Update LED trigger glow decay
            for lane in 0..NUM_LANES {
                let cnt = feedback.trig_counter[lane].load(std::sync::atomic::Ordering::Relaxed);
                if cnt != state.last_trig_counts[lane] {
                    state.last_trig_counts[lane] = cnt;
                    state.trig_glow[lane] = 1.0;
                } else {
                    state.trig_glow[lane] = (state.trig_glow[lane] - 0.12).max(0.0);
                }
            }

            if feedback
                .is_playing
                .load(std::sync::atomic::Ordering::Relaxed)
                || state.trig_glow.iter().any(|&g| g > 0.01)
            {
                egui_ctx.request_repaint();
            }

            egui::TopBottomPanel::top("top_bar")
                .exact_height(46.0)
                .frame(
                    egui::Frame::new()
                        .fill(BG_PANEL)
                        .inner_margin(egui::Margin::symmetric(10, 6)),
                )
                .show(egui_ctx, |ui| {
                    top_bar::draw_top_bar(ui, &params, &feedback, setter, state);
                });

            egui::TopBottomPanel::bottom("lower_panel")
                .resizable(true)
                .default_height(245.0)
                .height_range(150.0..=440.0)
                .frame(
                    egui::Frame::new()
                        .fill(BG_BASE)
                        .inner_margin(egui::Margin::symmetric(10, 4)),
                )
                .show(egui_ctx, |ui| {
                    ui.columns(2, |cols| {
                        // Left/Main: Selected Lane Bar Editor
                        egui::Frame::new()
                            .fill(BG_PANEL)
                            .inner_margin(egui::Margin::same(8))
                            .corner_radius(egui::CornerRadius::same(4))
                            .show(&mut cols[0], |ui| {
                                bar_editor::draw_bar_editor(ui, &params, &feedback, state);
                            });

                        egui::Frame::new()
                            .fill(BG_PANEL)
                            .inner_margin(egui::Margin::same(8))
                            .corner_radius(egui::CornerRadius::same(4))
                            .show(&mut cols[1], |ui| {
                                inspector::draw_inspector(ui, &params, setter, state);
                            });
                    });
                });

            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(BG_BASE)
                        .inner_margin(egui::Margin::symmetric(10, 6)),
                )
                .show(egui_ctx, |ui| {
                    matrix::draw_matrix(ui, &params, &feedback, setter, state);
                });
        },
    )
}
