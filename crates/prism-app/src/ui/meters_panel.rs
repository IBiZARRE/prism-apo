use egui::{Color32, CornerRadius, RichText, Sense, Stroke, StrokeKind, Ui};
use prism_core::ipc::TelemetrySnapshot;
use prism_core::{RackConfig, StageKind, CHANNEL_NAMES_7_1};

use crate::theme::{
    acrylic_card, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_ROSE, BORDER_SUBTLE,
    GLASS_RECESSED, TEXT_MUTED, TEXT_PRIMARY,
};
use crate::widgets::draw_segmented_led_meter;

/// Peak-hold ballistics for crisp floating peak LED indicators on the meter bridge.
pub struct MeterHoldState {
    in_hold_db: f32,
    out_hold_db: [f32; 8],
}

impl Default for MeterHoldState {
    fn default() -> Self {
        Self {
            in_hold_db: -96.0,
            out_hold_db: [-96.0; 8],
        }
    }
}

impl MeterHoldState {
    fn update(&mut self, in_db: f32, out_db: &[f32; 8], active_ch: usize) {
        if in_db >= self.in_hold_db {
            self.in_hold_db = in_db;
        } else {
            self.in_hold_db = (self.in_hold_db - 0.35).max(in_db).max(-96.0);
        }
        for c in 0..active_ch.min(8) {
            if out_db[c] >= self.out_hold_db[c] {
                self.out_hold_db[c] = out_db[c];
            } else {
                self.out_hold_db[c] = (self.out_hold_db[c] - 0.35).max(out_db[c]).max(-96.0);
            }
        }
    }
}

/// Right-hand mastering meter bridge: high-resolution segmented LED Input/Output Peak
/// & Gain Reduction bars plus interactive frosted-glass Signal Chain Order strip.
pub fn show_meters_and_chain_panel(
    ui: &mut Ui,
    rack: &mut RackConfig,
    telemetry: &TelemetrySnapshot,
    hold: &mut MeterHoldState,
    apo_online: bool,
) -> bool {
    let mut changed = false;

    acrylic_card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("LIVE METERS")
                    .size(11.5)
                    .strong()
                    .color(ACCENT_CYAN),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let tag = if apo_online {
                    format!("{} kHz / {}ch", telemetry.sample_rate / 1000, telemetry.channels)
                } else {
                    "Standby".into()
                };
                ui.label(RichText::new(tag).size(11.0).color(TEXT_MUTED));
            });
        });
        ui.add_space(6.0);

        let active_ch = (telemetry.channels as usize).clamp(2, 8);
        let in_max = telemetry.input_peak_db[..active_ch]
            .iter()
            .copied()
            .fold(-96.0_f32, f32::max);
        hold.update(in_max, &telemetry.output_peak_db, active_ch);

        let meter_h = 225.0;
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), meter_h), Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(8), GLASS_RECESSED);
        p.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0, BORDER_SUBTLE),
            StrokeKind::Inside,
        );

        // Columns: Input (IN) + active_ch Output channels + Gain Reduction (GR).
        let num_cols = active_ch + 2;
        let pad = 10.0;
        let usable_w = (rect.width() - pad * 2.0).max(20.0);
        let col_gap = if active_ch > 4 { 4.0 } else { 8.0 };
        let bar_w = ((usable_w - col_gap * (num_cols as f32 - 1.0)) / (num_cols as f32)).max(8.0);
        let top_y = rect.top() + 10.0;
        let bot_y = rect.bottom() - 20.0;
        let bar_h = (bot_y - top_y).max(20.0);

        // Col 0: Input Peak LED bar.
        draw_segmented_led_meter(
            p,
            rect.left() + pad,
            top_y,
            bar_w,
            bar_h,
            in_max,
            hold.in_hold_db,
            "IN",
            false,
        );

        // Cols 1..=active_ch: Per-channel Output Peak LED bars.
        for c in 0..active_ch {
            let x = rect.left() + pad + (c as f32 + 1.0) * (bar_w + col_gap);
            let label = if active_ch <= 2 {
                if c == 0 { "L" } else { "R" }
            } else {
                CHANNEL_NAMES_7_1[c]
            };
            draw_segmented_led_meter(
                p,
                x,
                top_y,
                bar_w,
                bar_h,
                telemetry.output_peak_db[c],
                hold.out_hold_db[c],
                label,
                false,
            );
        }

        // Last col: Gain Reduction LED bar (top-down amber/rose).
        let gr_x = rect.left() + pad + (active_ch as f32 + 1.0) * (bar_w + col_gap);
        draw_segmented_led_meter(
            p,
            gr_x,
            top_y,
            bar_w,
            bar_h,
            telemetry.gain_reduction_db,
            telemetry.gain_reduction_db,
            "GR",
            true,
        );

        ui.add_space(7.0);
        let out_max = telemetry.output_peak_db[..active_ch]
            .iter()
            .copied()
            .fold(-96.0_f32, f32::max);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("PEAK: {out_max:+.1} dB"))
                    .size(11.0)
                    .strong()
                    .color(if out_max > -0.2 { ACCENT_ROSE } else { TEXT_PRIMARY }),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("GR: -{:.1} dB", telemetry.gain_reduction_db.abs()))
                        .size(11.0)
                        .strong()
                        .color(ACCENT_AMBER),
                );
            });
        });
    });

    ui.add_space(10.0);

    // Signal Chain Order Card (reorderable DSP stages).
    acrylic_card(ui, |ui| {
        ui.label(
            RichText::new("SIGNAL CHAIN ORDER")
                .size(11.5)
                .strong()
                .color(ACCENT_CYAN),
        );
        ui.label(
            RichText::new("Audio flows top to bottom in 64-bit float")
                .size(10.5)
                .color(TEXT_MUTED),
        );
        ui.add_space(8.0);

        let len = rack.stage_order.len();
        let mut move_up: Option<usize> = None;
        let mut move_down: Option<usize> = None;

        for idx in 0..len {
            let stage = rack.stage_order[idx];
            let active = match stage {
                StageKind::ParametricEq => rack.eq.enabled,
                StageKind::Convolver => rack.convolver.enabled,
                StageKind::Surround => rack.surround.enabled,
                StageKind::PluginRack => rack.plugins.enabled && !rack.plugins.slots.is_empty(),
                StageKind::Dynamics => {
                    rack.dynamics.compressor_enabled
                        || rack.dynamics.limiter_enabled
                        || rack.dynamics.soft_clip_enabled
                }
            };

            let accent_dot = if active {
                if stage == StageKind::ParametricEq {
                    ACCENT_CYAN
                } else {
                    ACCENT_EMERALD
                }
            } else {
                Color32::from_rgb(90, 102, 122)
            };

            egui::Frame::NONE
                .fill(GLASS_RECESSED)
                .stroke(Stroke::new(
                    1.0,
                    if active {
                        Color32::from_rgba_unmultiplied(
                            accent_dot.r(),
                            accent_dot.g(),
                            accent_dot.b(),
                            105,
                        )
                    } else {
                        BORDER_SUBTLE
                    },
                ))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(egui::Margin::symmetric(9, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("●").size(10.0).color(accent_dot));
                        ui.label(
                            RichText::new(short_stage_label(stage))
                                .size(12.0)
                                .strong()
                                .color(if active { TEXT_PRIMARY } else { TEXT_MUTED }),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().button_padding = egui::vec2(5.0, 1.0);
                            if ui
                                .add_enabled(idx + 1 < len, egui::Button::new("↓").small())
                                .clicked()
                            {
                                move_down = Some(idx);
                            }
                            if ui
                                .add_enabled(idx > 0, egui::Button::new("↑").small())
                                .clicked()
                            {
                                move_up = Some(idx);
                            }
                        });
                    });
                });
            ui.add_space(4.0);
        }

        if let Some(i) = move_up {
            rack.stage_order.swap(i - 1, i);
            changed = true;
        }
        if let Some(i) = move_down {
            rack.stage_order.swap(i, i + 1);
            changed = true;
        }
    });

    changed
}

fn short_stage_label(s: StageKind) -> &'static str {
    match s {
        StageKind::ParametricEq => "Parametric EQ",
        StageKind::Convolver => "FFT Convolver",
        StageKind::Surround => "7.1 Surround",
        StageKind::PluginRack => "VST2/3 Rack",
        StageKind::Dynamics => "Comp / Limiter",
    }
}
