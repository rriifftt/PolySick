use std::hash::Hash;

use nih_plug::prelude::*;
use nih_plug_egui::egui;

use crate::editor::{set_param, EditorState};

const FOCUS_RING_COLOR: egui::Color32 = egui::Color32::from_rgb(100, 200, 255);

/// Range and keyboard stepping specification for an integer parameter widget.
#[derive(Clone, Copy, Debug)]
pub struct IntStepSpec {
    pub min: i32,
    pub max: i32,
    pub shift_step: i32,
}

impl IntStepSpec {
    pub const fn new(min: i32, max: i32, shift_step: i32) -> Self {
        Self {
            min,
            max,
            shift_step,
        }
    }
}

/// Range and keyboard stepping specification for a float parameter widget.
#[derive(Clone, Copy, Debug)]
pub struct FloatStepSpec {
    pub min: f32,
    pub max: f32,
    pub normal: f32,
    pub shift: f32,
    pub ctrl: f32,
}

impl FloatStepSpec {
    pub const fn new(min: f32, max: f32, normal: f32, shift: f32, ctrl: f32) -> Self {
        Self {
            min,
            max,
            normal,
            shift,
            ctrl,
        }
    }

    #[inline]
    fn step_for_mods(self, mods: egui::Modifiers) -> f32 {
        if mods.shift {
            self.shift
        } else if mods.ctrl {
            self.ctrl
        } else {
            self.normal
        }
    }
}

/// Display and keyboard-stepping specification for an enum ComboBox widget.
#[derive(Clone, Copy)]
pub struct EnumComboSpec<T: 'static> {
    pub width: f32,
    pub options: &'static [T],
    pub wrap: bool,
    pub label: fn(T) -> &'static str,
}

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

/// Shared arrow-key consumption for `DragValue`-like widgets that may also enter text editing.
fn consume_drag_arrow_step(
    ui: &mut egui::Ui,
    state: &mut EditorState,
    id: egui::Id,
    hovered: bool,
    allow_consume: bool,
) -> Option<(i32, egui::Modifiers)> {
    let is_target = check_arrow_target(ui, state, id, hovered);
    if !is_target || !allow_consume {
        return None;
    }
    let text_editing_this = ui.memory(|m| m.has_focus(id)) && ui.ctx().wants_keyboard_input();
    let text_editing_other = !text_editing_this && ui.ctx().wants_keyboard_input();
    if text_editing_other {
        return None;
    }

    // While typing in TextEdit, allow Left/Right for text cursor,
    // but let Up/Down immediately step the value and exit TextEdit.
    let allow_horiz = !text_editing_this;
    let step = consume_arrow_step(ui, allow_horiz)?;
    if text_editing_this {
        ui.memory_mut(|m| m.surrender_focus(id));
    }
    state.focused_param = Some(id);
    Some(step)
}

/// Handle arrow-key stepping for an integer `DragValue` widget bound to an `IntParam`.
/// Call right after `ui.add(DragValue::new(&mut val)...)`.
pub fn handle_int_drag_param(
    ui: &mut egui::Ui,
    resp: &egui::Response,
    val: i32,
    spec: IntStepSpec,
    param: &IntParam,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    let id = resp.id;
    if resp.changed() || resp.clicked() || resp.drag_started() {
        state.focused_param = Some(id);
    }

    if resp.changed() {
        set_param(setter, param, val.clamp(spec.min, spec.max));
    }

    if let Some((dir, mods)) = consume_drag_arrow_step(ui, state, id, resp.hovered(), true) {
        let step = if mods.shift { spec.shift_step } else { 1 };
        let next = (param.value() + dir * step).clamp(spec.min, spec.max);
        if next != param.value() {
            set_param(setter, param, next);
        }
    }

    paint_focus_ring(ui, resp.rect, state.focused_param == Some(id));
}

/// Handle arrow-key stepping for a float `DragValue` or `Slider` bound to a `FloatParam`.
pub fn handle_float_param(
    ui: &mut egui::Ui,
    resp: &egui::Response,
    val: f32,
    spec: FloatStepSpec,
    param: &FloatParam,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    let id = resp.id;
    if resp.changed() || resp.clicked() || resp.drag_started() {
        state.focused_param = Some(id);
    }

    if resp.changed() {
        set_param(setter, param, val.clamp(spec.min, spec.max));
    }

    if let Some((dir, mods)) =
        consume_drag_arrow_step(ui, state, id, resp.hovered(), !resp.changed())
    {
        let step = spec.step_for_mods(mods);
        let next = (param.value() + dir as f32 * step).clamp(spec.min, spec.max);
        if (next - param.value()).abs() > 1e-5 {
            set_param(setter, param, next);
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
    spec: FloatStepSpec,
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
            let step = spec.step_for_mods(mods);
            let next = (param.value() + dir as f32 * step).clamp(spec.min, spec.max);
            if (next - param.value()).abs() > 1e-5 {
                set_param(setter, param, next);
            }
        }
    }

    let mut val = param.value();
    let resp = ui.add(
        egui::Slider::new(&mut val, spec.min..=spec.max)
            .text(label)
            .fixed_decimals(1),
    );

    if resp.changed() || resp.clicked() || resp.drag_started() {
        state.focused_param = Some(id);
    }
    if resp.changed() {
        set_param(setter, param, val.clamp(spec.min, spec.max));
    }
    if resp.hovered() {
        state.next_hovered_param = Some(id);
    }

    paint_focus_ring(ui, resp.rect, state.focused_param == Some(id));
}

/// Draw an `egui::ComboBox` bound to an `EnumParam` with arrow-key stepping support.
pub fn combo_enum_param<T>(
    ui: &mut egui::Ui,
    id_salt: impl Hash,
    spec: EnumComboSpec<T>,
    param: &EnumParam<T>,
    setter: &ParamSetter,
    state: &mut EditorState,
) where
    T: Enum + PartialEq + Copy + 'static,
{
    let cur = param.value();
    let combo = egui::ComboBox::from_id_salt(id_salt)
        .width(spec.width)
        .selected_text((spec.label)(cur))
        .show_ui(ui, |ui| {
            for &opt in spec.options {
                if ui.selectable_label(cur == opt, (spec.label)(opt)).clicked() {
                    set_param(setter, param, opt);
                }
            }
        });
    handle_enum_arrows(ui, &combo.response, spec.options, spec.wrap, param, setter, state);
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
                    set_param(setter, param, options[next_idx]);
                }
            }
        }
    }

    paint_focus_ring(ui, resp.rect, state.focused_param == Some(id));
}
