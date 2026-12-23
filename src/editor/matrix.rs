use std::sync::atomic::Ordering;

use nih_plug::prelude::*;
use nih_plug_egui::egui;

use crate::editor::kb::{self, EnumComboSpec, IntStepSpec};
use crate::editor::{
    scale_color, set_param, EditorState, WindowDragEdge, BG_PANEL, CELL_INACTIVE, LANE_COLORS,
    TEXT_MUTED,
};
use crate::params::{
    midi_note_name, ClockDivision, EngineMode, LaneParams, LaneVoiceMode, PlayDirection,
    PolySickParams,
};
use crate::state::{StepState, UiFeedbackState, MAX_STEPS, NUM_LANES};

const LEFT_CONTROLS_W: f32 = 382.0;
const GRID_PAD_X: f32 = 6.0;
const STEP_1_32: IntStepSpec = IntStepSpec::new(1, 32, 4);

#[derive(Clone, Copy)]
struct GridMetrics {
    rect: egui::Rect,
    inner_left: f32,
    cell_w: f32,
    edge_hit_px: f32,
}

#[derive(Clone, Copy)]
struct WindowBounds {
    s_start: usize,
    s_end: usize,
    left_edge_x: f32,
    right_edge_x: f32,
}

impl GridMetrics {
    fn from_rect(rect: egui::Rect) -> Self {
        let inner_left = rect.left() + GRID_PAD_X;
        let inner_w = (rect.width() - 2.0 * GRID_PAD_X).max(32.0);
        let cell_w = inner_w / MAX_STEPS as f32;
        let edge_hit_px = (cell_w * 0.42).clamp(7.0, 10.0);
        Self {
            rect,
            inner_left,
            cell_w,
            edge_hit_px,
        }
    }

    fn window_bounds(self, lp: &LaneParams) -> WindowBounds {
        let s_start = (lp.start_step.value().min(lp.end_step.value()) - 1) as usize;
        let s_end = (lp.start_step.value().max(lp.end_step.value()) - 1) as usize;
        let left_edge_x = self.inner_left + s_start as f32 * self.cell_w;
        let right_edge_x = self.inner_left + (s_end + 1) as f32 * self.cell_w;
        WindowBounds {
            s_start,
            s_end,
            left_edge_x,
            right_edge_x,
        }
    }

    fn col_at_x(self, x: f32) -> usize {
        (((x - self.inner_left) / self.cell_w).floor() as isize)
            .clamp(0, (MAX_STEPS - 1) as isize) as usize
    }
}

pub fn draw_matrix(
    ui: &mut egui::Ui,
    params: &PolySickParams,
    feedback: &UiFeedbackState,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    ui.spacing_mut().item_spacing.y = 2.0;

    let avail_h = ui.available_height();
    let header_h = 18.0_f32;
    let per_row_overhead = 6.0_f32; // frame top/bottom margin (4px) + item_spacing.y (2px)
    let row_content_h = ((avail_h - header_h - (NUM_LANES as f32) * per_row_overhead)
        / NUM_LANES as f32)
        .clamp(22.0, 96.0);

    draw_step_header(ui, header_h);

    if !ui.input(|i| i.pointer.primary_down()) {
        state.drag_paint_target = None;
        state.window_drag = None;
    }

    egui::ScrollArea::vertical()
        .id_salt("matrix_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for lane in 0..NUM_LANES {
                draw_lane_row(ui, params, feedback, setter, state, lane, row_content_h);
            }
        });
}

fn draw_step_header(ui: &mut egui::Ui, header_h: f32) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(LEFT_CONTROLS_W + 4.0, header_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(
                    egui::RichText::new("Ctrl+Click: End | Alt+Click: Start | Drag Edge")
                        .size(9.5)
                        .color(TEXT_MUTED),
                );
            },
        );
        let grid_w = (ui.available_width() - 8.0).max(320.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(grid_w, header_h), egui::Sense::hover());
        let grid = GridMetrics::from_rect(rect);
        let painter = ui.painter();
        for s in (0..MAX_STEPS).step_by(4) {
            let x = grid.inner_left + s as f32 * grid.cell_w + grid.cell_w * 0.5;
            painter.text(
                egui::pos2(x, rect.center().y),
                egui::Align2::CENTER_CENTER,
                format!("{}", s + 1),
                egui::FontId::monospace(10.0),
                TEXT_MUTED,
            );
        }
    });
}

fn draw_lane_row(
    ui: &mut egui::Ui,
    params: &PolySickParams,
    feedback: &UiFeedbackState,
    setter: &ParamSetter,
    state: &mut EditorState,
    lane: usize,
    row_content_h: f32,
) {
    let row_fill = if state.selected_lane == lane {
        egui::Color32::from_rgb(32, 37, 46)
    } else {
        BG_PANEL
    };

    egui::Frame::new()
        .fill(row_fill)
        .corner_radius(egui::CornerRadius::same(3))
        .inner_margin(egui::Margin::symmetric(4, 2))
        .show(ui, |ui| {
            ui.set_height(row_content_h);
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                draw_lane_controls(ui, lane, &params.lanes[lane], row_content_h, setter, state);
                draw_step_grid(ui, lane, params, feedback, row_content_h, setter, state);
            });
        });
}

fn draw_lane_controls(
    ui: &mut egui::Ui,
    lane: usize,
    lp: &LaneParams,
    row_content_h: f32,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    let accent = LANE_COLORS[lane];
    let is_selected = state.selected_lane == lane;

    // Fixed-width left track control strip so all 8 step grids align pixel-perfectly
    ui.allocate_ui_with_layout(
        egui::vec2(LEFT_CONTROLS_W, row_content_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;

            // 1. Track Select Button
            let sel_btn = egui::Button::new(
                egui::RichText::new(format!("{}", lane + 1))
                    .strong()
                    .color(if is_selected {
                        egui::Color32::BLACK
                    } else {
                        accent
                    }),
            )
            .min_size(egui::vec2(22.0, 22.0))
            .fill(if is_selected {
                accent
            } else {
                egui::Color32::from_rgb(38, 43, 52)
            });
            if ui.add(sel_btn).clicked() {
                state.selected_lane = lane;
            }

            // 2. Mute / Solo
            let muted = lp.mute.value();
            let m_btn = egui::Button::new(egui::RichText::new("M").size(10.0))
                .min_size(egui::vec2(20.0, 20.0))
                .fill(if muted {
                    egui::Color32::from_rgb(200, 60, 60)
                } else {
                    egui::Color32::from_rgb(45, 50, 60)
                });
            if ui.add(m_btn).clicked() {
                set_param(setter, &lp.mute, !muted);
            }

            let solo = lp.solo.value();
            let s_btn = egui::Button::new(egui::RichText::new("S").size(10.0))
                .min_size(egui::vec2(20.0, 20.0))
                .fill(if solo {
                    egui::Color32::from_rgb(235, 190, 45)
                } else {
                    egui::Color32::from_rgb(45, 50, 60)
                });
            if ui.add(s_btn).clicked() {
                set_param(setter, &lp.solo, !solo);
            }

            // 3. Drum / Synth Mode toggle
            let vmode = lp.voice_mode.value();
            let vm_resp = ui.add(
                egui::Button::new(
                    egui::RichText::new(vmode.short_label())
                        .monospace()
                        .size(10.0),
                )
                .min_size(egui::vec2(32.0, 20.0)),
            );
            if vm_resp.clicked() {
                set_param(setter, &lp.voice_mode, vmode.toggled());
            }
            kb::handle_enum_arrows(
                ui,
                &vm_resp,
                LaneVoiceMode::ALL,
                true,
                &lp.voice_mode,
                setter,
                state,
            );

            // 4. MIDI Channel DragValue
            let mut ch = lp.midi_channel.value();
            let ch_resp = ui
                .add(
                    egui::DragValue::new(&mut ch)
                        .range(1..=16)
                        .prefix("Ch")
                        .speed(0.1),
                )
                .on_hover_text("MIDI Channel (1..16) | Arrow keys to adjust");
            kb::handle_int_drag_param(
                ui,
                &ch_resp,
                ch,
                IntStepSpec::new(1, 16, 4),
                &lp.midi_channel,
                setter,
                state,
            );

            // 5. Root Note DragValue
            let mut root = lp.root_note.value();
            let root_resp = ui
                .add(
                    egui::DragValue::new(&mut root)
                        .range(0..=127)
                        .custom_formatter(|v, _| midi_note_name(v as i32))
                        .speed(0.2),
                )
                .on_hover_text("Base / Root Note | Arrow keys (±1, Shift ±12)");
            kb::handle_int_drag_param(
                ui,
                &root_resp,
                root,
                IntStepSpec::new(0, 127, 12),
                &lp.root_note,
                setter,
                state,
            );

            // 6. Clock Div or Polyrhythm badge
            if lp.engine_mode.value() == EngineMode::Polymeter {
                kb::combo_enum_param(
                    ui,
                    format!("div_{lane}"),
                    EnumComboSpec {
                        width: 46.0,
                        options: ClockDivision::ALL,
                        wrap: false,
                        label: ClockDivision::short_label,
                    },
                    &lp.clock_div,
                    setter,
                    state,
                );
            } else {
                let len = (lp.end_step.value() - lp.start_step.value()).abs() + 1;
                ui.label(
                    egui::RichText::new(format!("PR:{len:2}"))
                        .monospace()
                        .size(11.0)
                        .color(accent),
                );
            }

            // 7. Direction selector button (cycle on click or arrow keys)
            let dir = lp.direction.value();
            let dir_resp = ui
                .add(
                    egui::Button::new(egui::RichText::new(dir.symbol()).monospace().size(10.0))
                        .min_size(egui::vec2(26.0, 20.0)),
                )
                .on_hover_text(format!("Direction: {dir:?} (click or arrow keys)"));
            if dir_resp.clicked() {
                set_param(setter, &lp.direction, dir.next());
            }
            kb::handle_enum_arrows(
                ui,
                &dir_resp,
                PlayDirection::ALL,
                true,
                &lp.direction,
                setter,
                state,
            );

            // 7.5. Compact per-track Start / End step controls (1..=32)
            let mut st_val = lp.start_step.value();
            let st_resp = ui
                .add(
                    egui::DragValue::new(&mut st_val)
                        .range(1..=32)
                        .prefix("S")
                        .speed(0.15),
                )
                .on_hover_text("Loop Start Step (1..32) | Arrow keys (±1, Shift ±4)");
            kb::handle_int_drag_param(
                ui,
                &st_resp,
                st_val,
                STEP_1_32,
                &lp.start_step,
                setter,
                state,
            );

            let mut en_val = lp.end_step.value();
            let en_resp = ui
                .add(
                    egui::DragValue::new(&mut en_val)
                        .range(1..=32)
                        .prefix("E")
                        .speed(0.15),
                )
                .on_hover_text("Loop End Step (1..32) | Arrow keys (±1, Shift ±4)");
            kb::handle_int_drag_param(
                ui,
                &en_resp,
                en_val,
                STEP_1_32,
                &lp.end_step,
                setter,
                state,
            );
        },
    );
}

fn draw_step_grid(
    ui: &mut egui::Ui,
    lane: usize,
    params: &PolySickParams,
    feedback: &UiFeedbackState,
    row_content_h: f32,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    let lp = &params.lanes[lane];
    let accent = LANE_COLORS[lane];
    let playhead = feedback.active_step[lane].load(Ordering::Relaxed);
    let glow = state.trig_glow[lane];

    let grid_w = (ui.available_width() - 4.0).max(320.0);
    let grid_h = (row_content_h - 4.0).max(18.0);
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(grid_w, grid_h), egui::Sense::click_and_drag());
    let grid = GridMetrics::from_rect(rect);
    let pre_win = grid.window_bounds(lp);

    let hovered_edge = resp
        .hover_pos()
        .and_then(|p| detect_edge(p.x, pre_win.left_edge_x, pre_win.right_edge_x, grid.edge_hit_px));

    // Start loop-window edge drag immediately on primary press over a handle
    // (avoids egui's drag-threshold displacement moving the pointer off the handle).
    let mods = ui.input(|i| i.modifiers);
    if state.window_drag.is_none()
        && !mods.ctrl
        && !mods.alt
        && !mods.shift
        && ui.input(|i| i.pointer.primary_pressed())
    {
        if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
            if rect.contains(origin) {
                if let Some(edge) =
                    detect_edge(origin.x, pre_win.left_edge_x, pre_win.right_edge_x, grid.edge_hit_px)
                {
                    state.selected_lane = lane;
                    state.window_drag = Some((lane, edge));
                    state.drag_paint_target = None;
                }
            }
        }
    }

    let active_edge = match state.window_drag {
        Some((drag_lane, edge)) if drag_lane == lane => Some(edge),
        _ => None,
    };

    // Show horizontal resize cursor when hovering or actively dragging a handle
    if active_edge.is_some() || (state.window_drag.is_none() && hovered_edge.is_some()) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }

    if let Some(edge) = active_edge {
        update_window_edge_drag(ui, grid, edge, lp, setter);
    } else if state.window_drag.is_none() {
        handle_step_cell_input(ui, &resp, grid, lane, params, setter, state);
    }

    // Recompute window bounds after any drag update so visuals have 0-frame lag
    let win = grid.window_bounds(lp);
    let painter = ui.painter();
    paint_step_cells(painter, grid, win, lane, params, playhead, glow);
    paint_loop_handles(
        painter,
        grid,
        win,
        accent,
        active_edge,
        hovered_edge,
        state.window_drag.is_some(),
    );
}

fn update_window_edge_drag(
    ui: &egui::Ui,
    grid: GridMetrics,
    edge: WindowDragEdge,
    lp: &LaneParams,
    setter: &ParamSetter,
) {
    let Some(pos) = ui.input(|i| i.pointer.interact_pos()) else {
        return;
    };
    let st_cur = lp.start_step.value();
    let en_cur = lp.end_step.value();
    let normal_order = st_cur <= en_cur;

    match edge {
        WindowDragEdge::End => {
            let snapped = ((pos.x - grid.inner_left) / grid.cell_w).round() as i32;
            let (param, cur, min_bound) = if normal_order {
                (&lp.end_step, en_cur, st_cur)
            } else {
                (&lp.start_step, st_cur, en_cur)
            };
            let clamped = snapped.clamp(min_bound, MAX_STEPS as i32);
            if clamped != cur {
                set_param(setter, param, clamped);
            }
        }
        WindowDragEdge::Start => {
            let snapped = ((pos.x - grid.inner_left) / grid.cell_w).round() as i32 + 1;
            let (param, cur, max_bound) = if normal_order {
                (&lp.start_step, st_cur, en_cur)
            } else {
                (&lp.end_step, en_cur, st_cur)
            };
            let clamped = snapped.clamp(1, max_bound);
            if clamped != cur {
                set_param(setter, param, clamped);
            }
        }
    }
}

fn handle_step_cell_input(
    ui: &egui::Ui,
    resp: &egui::Response,
    grid: GridMetrics,
    lane: usize,
    params: &PolySickParams,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    // Pointer interaction for step cells:
    // - Ctrl+Click or Middle-Click: set End Step directly
    // - Alt+Click: set Start Step directly
    // - Right-click or Shift+Click: toggle TIE
    // - Left-click/drag: paint ON/OFF
    let Some(pos) = resp.interact_pointer_pos() else {
        return;
    };
    let lp = &params.lanes[lane];
    let mods = ui.input(|i| i.modifiers);
    let col = grid.col_at_x(pos.x);

    if resp.middle_clicked() || (resp.clicked() && mods.ctrl) {
        state.selected_lane = lane;
        set_param(setter, &lp.end_step, (col + 1) as i32);
    } else if resp.clicked() && mods.alt {
        state.selected_lane = lane;
        set_param(setter, &lp.start_step, (col + 1) as i32);
    } else if resp.secondary_clicked() || (resp.clicked() && mods.shift) {
        state.selected_lane = lane;
        let mut d = params.seq_state.load_step(lane, col);
        d.state = if d.state == StepState::Tie {
            StepState::Off
        } else {
            StepState::Tie
        };
        params.seq_state.store_step(lane, col, d);
    } else if resp.drag_started_by(egui::PointerButton::Primary) {
        state.selected_lane = lane;
        let mut d = params.seq_state.load_step(lane, col);
        let paint_on = d.state == StepState::Off;
        state.drag_paint_target = Some((lane, paint_on));
        d.state = if paint_on {
            StepState::On
        } else {
            StepState::Off
        };
        params.seq_state.store_step(lane, col, d);
    } else if resp.dragged_by(egui::PointerButton::Primary) {
        if let Some((drag_lane, paint_on)) = state.drag_paint_target {
            if drag_lane == lane {
                let mut d = params.seq_state.load_step(lane, col);
                d.state = if paint_on {
                    StepState::On
                } else {
                    StepState::Off
                };
                params.seq_state.store_step(lane, col, d);
            }
        }
    } else if resp.clicked() {
        state.selected_lane = lane;
        let mut d = params.seq_state.load_step(lane, col);
        d.state = if d.state == StepState::Off {
            StepState::On
        } else {
            StepState::Off
        };
        params.seq_state.store_step(lane, col, d);
    }
}

fn paint_step_cells(
    painter: &egui::Painter,
    grid: GridMetrics,
    win: WindowBounds,
    lane: usize,
    params: &PolySickParams,
    playhead: u8,
    glow: f32,
) {
    let accent = LANE_COLORS[lane];

    for s in 0..MAX_STEPS {
        let x0 = grid.inner_left + s as f32 * grid.cell_w + 1.0;
        let x1 = grid.inner_left + (s + 1) as f32 * grid.cell_w - 1.0;
        let cell_rect = egui::Rect::from_min_max(
            egui::pos2(x0, grid.rect.top() + 1.0),
            egui::pos2(x1, grid.rect.bottom() - 1.0),
        );

        let in_window = s >= win.s_start && s <= win.s_end;
        let step_data = params.seq_state.load_step(lane, s);

        let base_fill = match step_data.state {
            StepState::Off => {
                if s % 4 == 0 {
                    egui::Color32::from_rgb(44, 50, 62)
                } else {
                    CELL_INACTIVE
                }
            }
            StepState::On => {
                let vel_scale = 0.45 + 0.55 * (step_data.velocity as f32 / 127.0);
                scale_color(accent, vel_scale)
            }
            StepState::Tie => scale_color(accent, 0.72),
        };

        let fill = if in_window {
            base_fill
        } else {
            scale_color(base_fill, 0.28)
        };

        painter.rect_filled(cell_rect, egui::CornerRadius::same(2), fill);

        // Tie horizontal bridge indicator
        if step_data.state == StepState::Tie && in_window {
            let bridge = egui::Rect::from_min_max(
                egui::pos2(cell_rect.left() - 3.0, cell_rect.center().y - 2.5),
                egui::pos2(cell_rect.right() - 2.0, cell_rect.center().y + 2.5),
            );
            painter.rect_filled(bridge, egui::CornerRadius::same(1), egui::Color32::WHITE);
        }

        // Ratchet indicator dots
        if step_data.state == StepState::On && step_data.ratchet_count > 1 && in_window {
            painter.text(
                egui::pos2(cell_rect.center().x, cell_rect.top() + 5.0),
                egui::Align2::CENTER_CENTER,
                format!("×{}", step_data.ratchet_count),
                egui::FontId::monospace(8.0),
                egui::Color32::BLACK,
            );
        }

        // Playhead outline
        if playhead as usize == s {
            let stroke_color = if glow > 0.1 {
                egui::Color32::WHITE
            } else {
                egui::Color32::from_rgb(200, 210, 225)
            };
            painter.rect_stroke(
                cell_rect,
                egui::CornerRadius::same(2),
                egui::Stroke::new(2.0_f32, stroke_color),
                egui::StrokeKind::Inside,
            );
        }
    }
}

fn paint_loop_handles(
    painter: &egui::Painter,
    grid: GridMetrics,
    win: WindowBounds,
    accent: egui::Color32,
    active_edge: Option<WindowDragEdge>,
    hovered_edge: Option<WindowDragEdge>,
    any_window_drag: bool,
) {
    let rect = grid.rect;

    // Loop window boundary markers + visible draggable edge handles
    let win_rect = egui::Rect::from_min_max(
        egui::pos2(win.left_edge_x, rect.top()),
        egui::pos2(win.right_edge_x, rect.bottom()),
    );
    painter.rect_stroke(
        win_rect,
        egui::CornerRadius::same(2),
        egui::Stroke::new(1.0_f32, scale_color(accent, 0.7)),
        egui::StrokeKind::Inside,
    );

    let left_hot = active_edge == Some(WindowDragEdge::Start)
        || (!any_window_drag && hovered_edge == Some(WindowDragEdge::Start));
    let right_hot = active_edge == Some(WindowDragEdge::End)
        || (!any_window_drag && hovered_edge == Some(WindowDragEdge::End));

    let left_x0 = if left_hot {
        win.left_edge_x - 1.5
    } else {
        win.left_edge_x
    };
    let left_handle = egui::Rect::from_min_max(
        egui::pos2(left_x0, rect.top()),
        egui::pos2(win.left_edge_x + 3.5, rect.bottom()),
    );
    painter.rect_filled(
        left_handle,
        egui::CornerRadius::same(1),
        if left_hot { egui::Color32::WHITE } else { accent },
    );

    let right_x1 = if right_hot {
        win.right_edge_x + 1.5
    } else {
        win.right_edge_x
    };
    let right_handle = egui::Rect::from_min_max(
        egui::pos2(win.right_edge_x - 3.5, rect.top()),
        egui::pos2(right_x1, rect.bottom()),
    );
    painter.rect_filled(
        right_handle,
        egui::CornerRadius::same(1),
        if right_hot { egui::Color32::WHITE } else { accent },
    );

    // Live step-length pill badge while dragging a loop edge
    if let Some(edge) = active_edge {
        let len = win.s_end - win.s_start + 1;
        let badge_text = format!("{}-{} ({}st)", win.s_start + 1, win.s_end + 1, len);
        let anchor_x = match edge {
            WindowDragEdge::Start => win.left_edge_x,
            WindowDragEdge::End => win.right_edge_x,
        };
        let badge_w = 72.0_f32;
        let badge_h = 15.0_f32;
        let bx = (anchor_x - badge_w * 0.5)
            .clamp(rect.left() + 2.0, rect.right() - badge_w - 2.0);
        let by = (rect.center().y - badge_h * 0.5).max(rect.top() + 1.0);
        let badge_rect =
            egui::Rect::from_min_size(egui::pos2(bx, by), egui::vec2(badge_w, badge_h));
        painter.rect_filled(
            badge_rect,
            egui::CornerRadius::same(3),
            egui::Color32::from_rgba_unmultiplied(12, 14, 18, 235),
        );
        painter.rect_stroke(
            badge_rect,
            egui::CornerRadius::same(3),
            egui::Stroke::new(1.0_f32, accent),
            egui::StrokeKind::Inside,
        );
        painter.text(
            badge_rect.center(),
            egui::Align2::CENTER_CENTER,
            badge_text,
            egui::FontId::monospace(9.5),
            egui::Color32::WHITE,
        );
    }
}

fn detect_edge(
    x: f32,
    left_edge_x: f32,
    right_edge_x: f32,
    hit_px: f32,
) -> Option<WindowDragEdge> {
    let dist_r = (x - right_edge_x).abs();
    let dist_l = (x - left_edge_x).abs();
    if dist_r <= hit_px && dist_l <= hit_px {
        if dist_r <= dist_l {
            Some(WindowDragEdge::End)
        } else {
            Some(WindowDragEdge::Start)
        }
    } else if dist_r <= hit_px {
        Some(WindowDragEdge::End)
    } else if dist_l <= hit_px {
        Some(WindowDragEdge::Start)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_edge_picks_nearest_within_tolerance() {
        assert_eq!(detect_edge(10.0, 10.0, 50.0, 8.0), Some(WindowDragEdge::Start));
        assert_eq!(detect_edge(52.0, 10.0, 50.0, 8.0), Some(WindowDragEdge::End));
        assert_eq!(detect_edge(30.0, 10.0, 50.0, 8.0), None);
        // When both handles overlap within hit_px, closer edge wins (ties prefer End)
        assert_eq!(detect_edge(15.0, 10.0, 20.0, 8.0), Some(WindowDragEdge::End));
        assert_eq!(detect_edge(13.0, 10.0, 20.0, 8.0), Some(WindowDragEdge::Start));
    }
}
