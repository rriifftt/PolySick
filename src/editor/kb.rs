use nih_plug::prelude::*;
use nih_plug_egui::egui;

use crate::editor::EditorState;

const FOCUS_RING_COLOR: egui::Color32 = egui::Color32::from_rgb(100, 200, 255);

/// Record hover state for this frame and check whether this widget is the active
/// target for keyboard arrow-key input.
pub fn check_arrow_target(
    ui: &egui::Ui,
    state: &mut EditorState,
    id: egui::Id,
    hovered: bool,
) -> bool {
    if hovered {
        state.next_hovered_param = Some(id);
    }
    if ui.memory(|m| m.any_popup_open()) {
        return false;
    }
    match state.hovered_param {
        Some(hov) => hov == id,
        None => hovered || state.focused_param == Some(id),
    }
}

/// Consume an arrow key press for stepping a parameter.
/// Returns `Some((delta, modifiers))` where `delta` is `+1` (Up/Right) or `-1` (Down/Left).
pub fn consume_arrow_step(
    ui: &mut egui::Ui,
    allow_horizontal: bool,
) -> Option<(i32, egui::Modifiers)> {
    if ui.memory(|m| m.any_popup_open()) {
        return None;
    }
    ui.input_mut(|i| {
        let mods = i.modifiers;
        if mods.alt {
            return None;
        }
        if i.consume_key(mods, egui::Key::ArrowUp) {
            return Some((1, mods));
        }
        if i.consume_key(mods, egui::Key::ArrowDown) {
            return Some((-1, mods));
        }
        if allow_horizontal {
            if i.consume_key(mods, egui::Key::ArrowRight) {
                return Some((1, mods));
            }
            if i.consume_key(mods, egui::Key::ArrowLeft) {
                return Some((-1, mods));
            }
        }
        None
    })
}

/// Draw a subtle focus ring around a widget when it is the currently focused parameter.
pub fn paint_focus_ring(ui: &egui::Ui, rect: egui::Rect, focused: bool) {
    if focused {
        ui.painter().rect_stroke(
            rect.expand(1.5),
            egui::CornerRadius::same(3),
            egui::Stroke::new(1.5_f32, FOCUS_RING_COLOR),
            egui::StrokeKind::Outside,
        );
    }
}

/// Handle arrow-key stepping for an integer `DragValue` widget bound to an `IntParam`.
/// Call right after `ui.add(DragValue::new(&mut val)...)`.
pub fn handle_int_drag_param(
    ui: &mut egui::Ui,
    resp: &egui::Response,
    val: i32,
    min: i32,
    max: i32,
    shift_step: i32,
    param: &IntParam,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    let id = resp.id;
    let interacted = resp.changed() || resp.clicked() || resp.drag_started();
    if interacted {
        state.focused_param = Some(id);
    }

    if resp.changed() {
        setter.begin_set_parameter(param);
        setter.set_parameter(param, val.clamp(min, max));
        setter.end_set_parameter(param);
    }

    let is_target = check_arrow_target(ui, state, id, resp.hovered());
    if is_target {
        let text_editing_this =
            ui.memory(|m| m.has_focus(id)) && ui.ctx().wants_keyboard_input();
        let text_editing_other = !text_editing_this && ui.ctx().wants_keyboard_input();

        if !text_editing_other {
            // While typing in TextEdit, allow Left/Right for text cursor,
            // but let Up/Down immediately step the value and exit TextEdit.
            let allow_horiz = !text_editing_this;
            if let Some((dir, mods)) = consume_arrow_step(ui, allow_horiz) {
                if text_editing_this {
                    ui.memory_mut(|m| m.surrender_focus(id));
                }
                state.focused_param = Some(id);
                let step = if mods.shift { shift_step } else { 1 };
                let next = (param.value() + dir * step).clamp(min, max);
                if next != param.value() {
                    setter.begin_set_parameter(param);
                    setter.set_parameter(param, next);
                    setter.end_set_parameter(param);
                }
            }
        }
    }

    paint_focus_ring(ui, resp.rect, state.focused_param == Some(id));
}

/// Handle arrow-key stepping for a float `DragValue` or `Slider` bound to a `FloatParam`.
pub fn handle_float_param(
    ui: &mut egui::Ui,
    resp: &egui::Response,
    val: f32,
    min: f32,
    max: f32,
    normal_step: f32,
    shift_step: f32,
    ctrl_step: f32,
    param: &FloatParam,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    let id = resp.id;
    let interacted = resp.changed() || resp.clicked() || resp.drag_started();
    if interacted {
        state.focused_param = Some(id);
    }

    if resp.changed() {
        setter.begin_set_parameter(param);
        setter.set_parameter(param, val.clamp(min, max));
        setter.end_set_parameter(param);
    }

    let is_target = check_arrow_target(ui, state, id, resp.hovered());
    if is_target && !resp.changed() {
        let text_editing_this =
            ui.memory(|m| m.has_focus(id)) && ui.ctx().wants_keyboard_input();
        let text_editing_other = !text_editing_this && ui.ctx().wants_keyboard_input();

        if !text_editing_other {
            let allow_horiz = !text_editing_this;
            if let Some((dir, mods)) = consume_arrow_step(ui, allow_horiz) {
                if text_editing_this {
                    ui.memory_mut(|m| m.surrender_focus(id));
                }
                state.focused_param = Some(id);
                let step = if mods.shift {
                    shift_step
                } else if mods.ctrl {
                    ctrl_step
                } else {
                    normal_step
                };
                let next = (param.value() + dir as f32 * step).clamp(min, max);
                if (next - param.value()).abs() > 1e-5 {
                    setter.begin_set_parameter(param);
                    setter.set_parameter(param, next);
                    setter.end_set_parameter(param);
                }
            }
        }
    }

    paint_focus_ring(ui, resp.rect, state.focused_param == Some(id));
}

/// Draw a `Slider` bound to a `FloatParam` with consistent arrow-key stepping
/// (handled before `Slider` so egui's built-in slider step does not conflict).
pub fn slider_float_param(
    ui: &mut egui::Ui,
    id_salt: &str,
    label: &str,
    min: f32,
    max: f32,
    normal_step: f32,
    shift_step: f32,
    ctrl_step: f32,
    param: &FloatParam,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    let id = ui.make_persistent_id(id_salt);
    let pre_target = !ui.memory(|m| m.any_popup_open())
        && !ui.ctx().wants_keyboard_input()
        && match state.hovered_param {
            Some(hov) => hov == id,
            None => state.focused_param == Some(id),
        };

    if pre_target {
        if let Some((dir, mods)) = consume_arrow_step(ui, true) {
            state.focused_param = Some(id);
            let step = if mods.shift {
                shift_step
            } else if mods.ctrl {
                ctrl_step
            } else {
                normal_step
            };
            let next = (param.value() + dir as f32 * step).clamp(min, max);
            if (next - param.value()).abs() > 1e-5 {
                setter.begin_set_parameter(param);
                setter.set_parameter(param, next);
                setter.end_set_parameter(param);
            }
        }
    }

    let mut val = param.value();
    let resp = ui.add(
        egui::Slider::new(&mut val, min..=max)
            .text(label)
            .fixed_decimals(1),
    );

    if resp.changed() || resp.clicked() || resp.drag_started() {
        state.focused_param = Some(id);
    }
    if resp.changed() {
        setter.begin_set_parameter(param);
        setter.set_parameter(param, val.clamp(min, max));
        setter.end_set_parameter(param);
    }
    if resp.hovered() {
        state.next_hovered_param = Some(id);
    }

    paint_focus_ring(ui, resp.rect, state.focused_param == Some(id));
}

/// Handle arrow-key stepping for a `ComboBox` or cycle button bound to an `EnumParam`.
pub fn handle_enum_arrows<T>(
    ui: &mut egui::Ui,
    resp: &egui::Response,
    options: &[T],
    wrap: bool,
    param: &EnumParam<T>,
    setter: &ParamSetter,
    state: &mut EditorState,
) where
    T: Enum + PartialEq + Copy + 'static,
{
    let id = resp.id;
    if resp.clicked() {
        state.focused_param = Some(id);
    }

    let is_target = check_arrow_target(ui, state, id, resp.hovered());
    if is_target && !ui.ctx().wants_keyboard_input() {
        if let Some((dir, _)) = consume_arrow_step(ui, true) {
            state.focused_param = Some(id);
            let cur = param.value();
            if let Some(idx) = options.iter().position(|&x| x == cur) {
                let len = options.len() as isize;
                let next_idx = if wrap {
                    (idx as isize + dir as isize).rem_euclid(len) as usize
                } else {
                    (idx as isize + dir as isize).clamp(0, len - 1) as usize
                };
                if next_idx != idx {
                    setter.begin_set_parameter(param);
                    setter.set_parameter(param, options[next_idx]);
                    setter.end_set_parameter(param);
                }
            }
        }
    }

    paint_focus_ring(ui, resp.rect, state.focused_param == Some(id));
}
