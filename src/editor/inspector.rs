use nih_plug::prelude::*;
use nih_plug_egui::egui;

use crate::editor::kb::{self, EnumComboSpec, FloatStepSpec, IntStepSpec};
use crate::editor::{set_param, EditorState, LANE_COLORS, TEXT_MUTED};
use crate::engine::euclidean::generate_euclidean;
use crate::params::{
    ClockDivision, EngineMode, InterLaneMode, InterLaneSource, LaneParams, PolySickParams,
    PolyrhythmSpan,
};
use crate::state::{CcCurve, CcStepMode, StepState, MAX_STEPS};

const STEP_1_32: IntStepSpec = IntStepSpec::new(1, 32, 4);

pub fn draw_inspector(
    ui: &mut egui::Ui,
    params: &PolySickParams,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    let lane = state.selected_lane;
    let lp = &params.lanes[lane];
    let accent = LANE_COLORS[lane];

    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("Track {} Inspector", lane + 1))
                    .strong()
                    .color(accent),
            );
        });
        ui.separator();

        draw_window_and_timing(ui, lp, setter, state);
        draw_groove_section(ui, lp, setter, state);
        ui.separator();

        draw_euclidean_section(ui, params, lane, setter, state);
        ui.separator();

        draw_inter_lane_section(ui, lp, setter, state);
        ui.separator();

        draw_cc_mod_section(ui, params, lane, setter, state);
    });
}

fn draw_window_and_timing(
    ui: &mut egui::Ui,
    lp: &LaneParams,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Window:").color(TEXT_MUTED));
        let mut st = lp.start_step.value();
        let st_resp = ui.add(egui::DragValue::new(&mut st).range(1..=32).prefix("Start "));
        kb::handle_int_drag_param(ui, &st_resp, st, STEP_1_32, &lp.start_step, setter, state);

        let mut en = lp.end_step.value();
        let en_resp = ui.add(egui::DragValue::new(&mut en).range(1..=32).prefix("End "));
        kb::handle_int_drag_param(ui, &en_resp, en, STEP_1_32, &lp.end_step, setter, state);

        let em = lp.engine_mode.value();
        if ui
            .selectable_label(em == EngineMode::Polymeter, "Polymeter")
            .clicked()
        {
            set_param(setter, &lp.engine_mode, EngineMode::Polymeter);
        }
        if ui
            .selectable_label(em == EngineMode::Polyrhythm, "Polyrhythm")
            .clicked()
        {
            set_param(setter, &lp.engine_mode, EngineMode::Polyrhythm);
        }
    });

    if lp.engine_mode.value() == EngineMode::Polyrhythm {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("PR Span:").color(TEXT_MUTED));
            kb::combo_enum_param(
                ui,
                "insp_pr_span",
                EnumComboSpec {
                    width: 90.0,
                    options: PolyrhythmSpan::ALL,
                    wrap: false,
                    label: PolyrhythmSpan::label,
                },
                &lp.polyrhythm_span,
                setter,
                state,
            );
        });
    }
}

fn draw_groove_section(
    ui: &mut egui::Ui,
    lp: &LaneParams,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Groove:").color(TEXT_MUTED));
        kb::slider_float_param(
            ui,
            "insp_swing",
            "Swing%",
            FloatStepSpec::new(0.0, 75.0, 1.0, 0.1, 5.0),
            &lp.swing,
            setter,
            state,
        );
    });
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Shift: ").color(TEXT_MUTED));
        kb::slider_float_param(
            ui,
            "insp_micro_shift",
            "Micro%",
            FloatStepSpec::new(-50.0, 50.0, 1.0, 0.1, 5.0),
            &lp.micro_shift,
            setter,
            state,
        );
    });
}

fn draw_euclidean_section(
    ui: &mut egui::Ui,
    params: &PolySickParams,
    lane: usize,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    let lp = &params.lanes[lane];
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Euclidean:").strong());
        let mut st = lp.euclid_steps.value();
        let mut pl = lp.euclid_pulses.value();
        let mut rt = lp.euclid_rot.value();

        let n_resp = ui.add(egui::DragValue::new(&mut st).range(1..=32).prefix("N:"));
        kb::handle_int_drag_param(ui, &n_resp, st, STEP_1_32, &lp.euclid_steps, setter, state);

        let k_resp = ui.add(egui::DragValue::new(&mut pl).range(0..=32).prefix("K:"));
        kb::handle_int_drag_param(
            ui,
            &k_resp,
            pl,
            IntStepSpec::new(0, 32, 4),
            &lp.euclid_pulses,
            setter,
            state,
        );

        let r_resp = ui.add(egui::DragValue::new(&mut rt).range(0..=31).prefix("R:"));
        kb::handle_int_drag_param(
            ui,
            &r_resp,
            rt,
            IntStepSpec::new(0, 31, 4),
            &lp.euclid_rot,
            setter,
            state,
        );

        if ui.button("Apply").clicked() {
            let n = lp.euclid_steps.value().clamp(1, 32) as usize;
            let k = (lp.euclid_pulses.value().clamp(0, 32) as usize).min(n);
            let r = lp.euclid_rot.value().clamp(0, 31) as usize;
            let pat = generate_euclidean(n, k, r);

            let start_0 = (lp.start_step.value().clamp(1, 32) - 1) as usize;
            let end_1 = (start_0 + n).min(MAX_STEPS) as i32;

            for (i, &hit) in pat.iter().enumerate().take(n) {
                let target = start_0 + i;
                if target < MAX_STEPS {
                    let mut d = params.seq_state.load_step(lane, target);
                    d.state = if hit { StepState::On } else { StepState::Off };
                    params.seq_state.store_step(lane, target, d);
                }
            }
            set_param(setter, &lp.end_step, end_1);
        }
    });
}

fn draw_inter_lane_section(
    ui: &mut egui::Ui,
    lp: &LaneParams,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Inter-Lane:").strong());
        kb::combo_enum_param(
            ui,
            "insp_il_src",
            EnumComboSpec {
                width: 72.0,
                options: InterLaneSource::ALL,
                wrap: false,
                label: InterLaneSource::label,
            },
            &lp.inter_source,
            setter,
            state,
        );

        kb::combo_enum_param(
            ui,
            "insp_il_mode",
            EnumComboSpec {
                width: 72.0,
                options: InterLaneMode::ALL,
                wrap: false,
                label: InterLaneMode::label,
            },
            &lp.inter_mode,
            setter,
            state,
        );

        if lp.inter_mode.value() == InterLaneMode::Duck {
            let mut amt = lp.inter_duck_amt.value();
            let duck_resp = ui.add(
                egui::DragValue::new(&mut amt)
                    .range(0.0..=100.0)
                    .suffix("%"),
            );
            kb::handle_float_param(
                ui,
                &duck_resp,
                amt,
                FloatStepSpec::new(0.0, 100.0, 1.0, 0.5, 5.0),
                &lp.inter_duck_amt,
                setter,
                state,
            );
        }
    });
}

fn draw_cc_mod_section(
    ui: &mut egui::Ui,
    params: &PolySickParams,
    lane: usize,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    let lp = &params.lanes[lane];
    ui.horizontal(|ui| {
        let mut en = lp.cc_enabled.value();
        if ui.checkbox(&mut en, "CC Mod").changed() {
            set_param(setter, &lp.cc_enabled, en);
        }
        let mut cc_num = lp.cc_number.value();
        let cc_resp = ui.add(egui::DragValue::new(&mut cc_num).range(0..=119).prefix("CC#"));
        kb::handle_int_drag_param(
            ui,
            &cc_resp,
            cc_num,
            IntStepSpec::new(0, 119, 10),
            &lp.cc_number,
            setter,
            state,
        );

        kb::combo_enum_param(
            ui,
            "insp_cc_div",
            EnumComboSpec {
                width: 48.0,
                options: ClockDivision::ALL,
                wrap: false,
                label: ClockDivision::short_label,
            },
            &lp.cc_clock_div,
            setter,
            state,
        );

        let mut cc_st = lp.cc_start_step.value();
        let cc_st_resp = ui.add(egui::DragValue::new(&mut cc_st).range(1..=32).prefix("S:"));
        kb::handle_int_drag_param(
            ui,
            &cc_st_resp,
            cc_st,
            STEP_1_32,
            &lp.cc_start_step,
            setter,
            state,
        );

        let mut cc_en = lp.cc_end_step.value();
        let cc_en_resp = ui.add(egui::DragValue::new(&mut cc_en).range(1..=32).prefix("E:"));
        kb::handle_int_drag_param(
            ui,
            &cc_en_resp,
            cc_en,
            STEP_1_32,
            &lp.cc_end_step,
            setter,
            state,
        );
    });

    // Quick batch CC mode/curve buttons for the active lane
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("CC Style:").color(TEXT_MUTED));
        if ui.small_button("All Step").clicked() {
            set_all_cc_style(params, lane, CcStepMode::Fixed, CcCurve::Step);
        }
        if ui.small_button("All S&H").clicked() {
            set_all_cc_style(params, lane, CcStepMode::SampleAndHold, CcCurve::Step);
        }
        if ui.small_button("All Smooth").clicked() {
            set_all_cc_style(params, lane, CcStepMode::Fixed, CcCurve::SmoothCosine);
        }
    });
}

fn set_all_cc_style(params: &PolySickParams, lane: usize, mode: CcStepMode, curve: CcCurve) {
    for s in 0..MAX_STEPS {
        let mut c = params.seq_state.load_cc_step(lane, s);
        c.mode = mode;
        c.curve = curve;
        if mode == CcStepMode::SampleAndHold && c.rand_depth == 0 {
            c.rand_depth = 32;
        }
        params.seq_state.store_cc_step(lane, s, c);
    }
}
