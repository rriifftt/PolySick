use nih_plug::prelude::*;
use nih_plug_egui::egui;

use crate::editor::{kb, EditorState, LANE_COLORS, TEXT_MUTED};
use crate::engine::euclidean::generate_euclidean;
use crate::params::{
    ClockDivision, EngineMode, InterLaneMode, InterLaneSource, PolySickParams, PolyrhythmSpan,
};
use crate::state::{CcCurve, CcStepMode, StepState, MAX_STEPS};

const ALL_PR_SPANS: &[PolyrhythmSpan] = &[
    PolyrhythmSpan::Beats1,
    PolyrhythmSpan::Beats2,
    PolyrhythmSpan::Bar1,
    PolyrhythmSpan::Bars2,
    PolyrhythmSpan::Bars4,
];

const ALL_IL_SOURCES: &[InterLaneSource] = &[
    InterLaneSource::None,
    InterLaneSource::Track1,
    InterLaneSource::Track2,
    InterLaneSource::Track3,
    InterLaneSource::Track4,
    InterLaneSource::Track5,
    InterLaneSource::Track6,
    InterLaneSource::Track7,
    InterLaneSource::Track8,
];

const ALL_IL_MODES: &[InterLaneMode] = &[
    InterLaneMode::Off,
    InterLaneMode::Exclude,
    InterLaneMode::Duck,
];

const ALL_CC_DIVS: &[ClockDivision] = &[
    ClockDivision::Div8,
    ClockDivision::Div4,
    ClockDivision::Div3,
    ClockDivision::Div2,
    ClockDivision::Dotted16,
    ClockDivision::Mult1,
    ClockDivision::Mult1_5,
    ClockDivision::Mult2,
    ClockDivision::Mult3,
];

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

        // 1. Loop Window & Timing Mode
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Window:").color(TEXT_MUTED));
            let mut st = lp.start_step.value();
            let st_resp = ui.add(egui::DragValue::new(&mut st).range(1..=32).prefix("Start "));
            kb::handle_int_drag_param(ui, &st_resp, st, 1, 32, 4, &lp.start_step, setter, state);

            let mut en = lp.end_step.value();
            let en_resp = ui.add(egui::DragValue::new(&mut en).range(1..=32).prefix("End "));
            kb::handle_int_drag_param(ui, &en_resp, en, 1, 32, 4, &lp.end_step, setter, state);

            let em = lp.engine_mode.value();
            if ui
                .selectable_label(em == EngineMode::Polymeter, "Polymeter")
                .clicked()
            {
                setter.begin_set_parameter(&lp.engine_mode);
                setter.set_parameter(&lp.engine_mode, EngineMode::Polymeter);
                setter.end_set_parameter(&lp.engine_mode);
            }
            if ui
                .selectable_label(em == EngineMode::Polyrhythm, "Polyrhythm")
                .clicked()
            {
                setter.begin_set_parameter(&lp.engine_mode);
                setter.set_parameter(&lp.engine_mode, EngineMode::Polyrhythm);
                setter.end_set_parameter(&lp.engine_mode);
            }
        });

        if lp.engine_mode.value() == EngineMode::Polyrhythm {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("PR Span:").color(TEXT_MUTED));
                let cur_span = lp.polyrhythm_span.value();
                let pr_combo = egui::ComboBox::from_id_salt("insp_pr_span")
                    .width(90.0)
                    .selected_text(format!("{cur_span:?}"))
                    .show_ui(ui, |ui| {
                        for &sp in ALL_PR_SPANS {
                            if ui.selectable_label(cur_span == sp, format!("{sp:?}")).clicked() {
                                setter.begin_set_parameter(&lp.polyrhythm_span);
                                setter.set_parameter(&lp.polyrhythm_span, sp);
                                setter.end_set_parameter(&lp.polyrhythm_span);
                            }
                        }
                    });
                kb::handle_enum_arrows(
                    ui,
                    &pr_combo.response,
                    ALL_PR_SPANS,
                    false,
                    &lp.polyrhythm_span,
                    setter,
                    state,
                );
            });
        }

        // 2. Groove (Swing / Micro-timing Shift)
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Groove:").color(TEXT_MUTED));
            kb::slider_float_param(
                ui,
                "insp_swing",
                "Swing%",
                0.0,
                75.0,
                1.0,
                0.1,
                5.0,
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
                -50.0,
                50.0,
                1.0,
                0.1,
                5.0,
                &lp.micro_shift,
                setter,
                state,
            );
        });

        ui.separator();

        // 3. Euclidean Generator
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Euclidean:").strong());
            let mut st = lp.euclid_steps.value();
            let mut pl = lp.euclid_pulses.value();
            let mut rt = lp.euclid_rot.value();

            let n_resp = ui.add(egui::DragValue::new(&mut st).range(1..=32).prefix("N:"));
            kb::handle_int_drag_param(ui, &n_resp, st, 1, 32, 4, &lp.euclid_steps, setter, state);

            let k_resp = ui.add(egui::DragValue::new(&mut pl).range(0..=32).prefix("K:"));
            kb::handle_int_drag_param(ui, &k_resp, pl, 0, 32, 4, &lp.euclid_pulses, setter, state);

            let r_resp = ui.add(egui::DragValue::new(&mut rt).range(0..=31).prefix("R:"));
            kb::handle_int_drag_param(ui, &r_resp, rt, 0, 31, 4, &lp.euclid_rot, setter, state);

            if ui.button("Apply").clicked() {
                let n = lp.euclid_steps.value().clamp(1, 32) as usize;
                let k = (lp.euclid_pulses.value().clamp(0, 32) as usize).min(n);
                let r = lp.euclid_rot.value().clamp(0, 31) as usize;
                let pat = generate_euclidean(n, k, r);

                let start_0 = (lp.start_step.value().clamp(1, 32) - 1) as usize;
                let end_1 = (start_0 + n).min(MAX_STEPS) as i32;

                for i in 0..n {
                    let target = start_0 + i;
                    if target < MAX_STEPS {
                        let mut d = params.seq_state.load_step(lane, target);
                        d.state = if pat[i] {
                            StepState::On
                        } else {
                            StepState::Off
                        };
                        params.seq_state.store_step(lane, target, d);
                    }
                }
                setter.begin_set_parameter(&lp.end_step);
                setter.set_parameter(&lp.end_step, end_1);
                setter.end_set_parameter(&lp.end_step);
            }
        });

        ui.separator();

        // 4. Inter-Lane Conditions
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Inter-Lane:").strong());
            let cur_src = lp.inter_source.value();
            let src_combo = egui::ComboBox::from_id_salt("insp_il_src")
                .width(72.0)
                .selected_text(format!("{cur_src:?}"))
                .show_ui(ui, |ui| {
                    for &src in ALL_IL_SOURCES {
                        if ui.selectable_label(cur_src == src, format!("{src:?}")).clicked() {
                            setter.begin_set_parameter(&lp.inter_source);
                            setter.set_parameter(&lp.inter_source, src);
                            setter.end_set_parameter(&lp.inter_source);
                        }
                    }
                });
            kb::handle_enum_arrows(
                ui,
                &src_combo.response,
                ALL_IL_SOURCES,
                false,
                &lp.inter_source,
                setter,
                state,
            );

            let cur_mode = lp.inter_mode.value();
            let mode_combo = egui::ComboBox::from_id_salt("insp_il_mode")
                .width(72.0)
                .selected_text(format!("{cur_mode:?}"))
                .show_ui(ui, |ui| {
                    for &m in ALL_IL_MODES {
                        if ui.selectable_label(cur_mode == m, format!("{m:?}")).clicked() {
                            setter.begin_set_parameter(&lp.inter_mode);
                            setter.set_parameter(&lp.inter_mode, m);
                            setter.end_set_parameter(&lp.inter_mode);
                        }
                    }
                });
            kb::handle_enum_arrows(
                ui,
                &mode_combo.response,
                ALL_IL_MODES,
                false,
                &lp.inter_mode,
                setter,
                state,
            );

            if cur_mode == InterLaneMode::Duck {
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
                    0.0,
                    100.0,
                    1.0,
                    0.5,
                    5.0,
                    &lp.inter_duck_amt,
                    setter,
                    state,
                );
            }
        });

        ui.separator();

        // 5. Polymeter CC Modulator
        ui.horizontal(|ui| {
            let mut en = lp.cc_enabled.value();
            if ui.checkbox(&mut en, "CC Mod").changed() {
                setter.begin_set_parameter(&lp.cc_enabled);
                setter.set_parameter(&lp.cc_enabled, en);
                setter.end_set_parameter(&lp.cc_enabled);
            }
            let mut cc_num = lp.cc_number.value();
            let cc_resp = ui.add(egui::DragValue::new(&mut cc_num).range(0..=119).prefix("CC#"));
            kb::handle_int_drag_param(ui, &cc_resp, cc_num, 0, 119, 10, &lp.cc_number, setter, state);

            let cur_div = lp.cc_clock_div.value();
            let cc_div_combo = egui::ComboBox::from_id_salt("insp_cc_div")
                .width(48.0)
                .selected_text(cur_div.short_label())
                .show_ui(ui, |ui| {
                    for &d in ALL_CC_DIVS {
                        if ui.selectable_label(cur_div == d, d.short_label()).clicked() {
                            setter.begin_set_parameter(&lp.cc_clock_div);
                            setter.set_parameter(&lp.cc_clock_div, d);
                            setter.end_set_parameter(&lp.cc_clock_div);
                        }
                    }
                });
            kb::handle_enum_arrows(
                ui,
                &cc_div_combo.response,
                ALL_CC_DIVS,
                false,
                &lp.cc_clock_div,
                setter,
                state,
            );

            let mut cc_st = lp.cc_start_step.value();
            let mut cc_en = lp.cc_end_step.value();
            let cc_st_resp = ui.add(egui::DragValue::new(&mut cc_st).range(1..=32).prefix("S:"));
            kb::handle_int_drag_param(
                ui,
                &cc_st_resp,
                cc_st,
                1,
                32,
                4,
                &lp.cc_start_step,
                setter,
                state,
            );
            let cc_en_resp = ui.add(egui::DragValue::new(&mut cc_en).range(1..=32).prefix("E:"));
            kb::handle_int_drag_param(
                ui,
                &cc_en_resp,
                cc_en,
                1,
                32,
                4,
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
