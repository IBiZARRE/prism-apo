use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui};
use prism_core::ipc::TelemetrySnapshot;
use prism_core::{RackConfig, StageKind, CHANNEL_NAMES_7_1};

use crate::theme::{
    card_frame, db_meter_color, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_ROSE, BG_DEEP,
    BORDER_SUBTLE, TEXT_MUTED, TEXT_PRIMARY,
};

/// Right-hand mastering sidebar: live multi-channel Input/Output Peak meters,
/// Limiter Gain Reduction bar, and interactive DSP Signal Chain order controls.
pub fn show_meters_and_chain_panel(
    ui: &mut Ui,
    rack: &mut RackConfig,
    telemetry: &TelemetrySnapshot,
    apo_online: bool,
) -> bool {
    let mut changed = false;

    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("LIVE METERS").size(12.0).strong().color(ACCENT_CYAN));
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
        let meter_h = 190.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), meter_h), Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(6), BG_DEEP);
        p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, BORDER_SUBTLE), StrokeKind::Inside);

        // Draw horizontal dB ticks (-48, -24, -12, -6, 0 dB).
        for db in [-48.0_f32, -24.0, -12.0, -6.0, 0.0] {
            let norm = db_to_norm(db);
            let y = rect.bottom() - 18.0 - norm * (rect.height() - 28.0);
            p.line_segment(
                [Pos2::new(rect.left() + 4.0, y), Pos2::new(rect.right() - 4.0, y)],
                Stroke::new(0.7, Color32::from_rgba_unmultiplied(148, 163, 184, 35)),
            );
        }

        // Columns: Input L/R + Output channels (up to active_ch) + GR bar.
        let num_cols = active_ch + 2; // In Avg + active_ch Out + GR
        let pad = 6.0;
        let usable_w = (rect.width() - pad * 2.0).max(20.0);
        let col_gap = 4.0;
        let bar_w = ((usable_w - col_gap * (num_cols as f32 - 1.0)) / (num_cols as f32)).max(6.0);
        let top_y = rect.top() + 10.0;
        let bot_y = rect.bottom() - 18.0;
        let bar_h = (bot_y - top_y).max(20.0);

        // Col 0: Input Peak (max across channels).
        let in_max = telemetry.input_peak_db[..active_ch]
            .iter()
            .copied()
            .fold(-96.0_f32, f32::max);
        draw_vertical_meter(
            p,
            rect.left() + pad,
            top_y,
            bar_w,
            bar_h,
            in_max,
            "IN",
            ACCENT_CYAN,
        );

        // Cols 1..=active_ch: Per-channel Output Peak meters.
        for c in 0..active_ch {
            let x = rect.left() + pad + (c as f32 + 1.0) * (bar_w + col_gap);
            let db = telemetry.output_peak_db[c];
            let label = if active_ch <= 2 {
                if c == 0 { "L" } else { "R" }
            } else {
                CHANNEL_NAMES_7_1[c]
            };
            draw_vertical_meter(p, x, top_y, bar_w, bar_h, db, label, db_meter_color(db));
        }

        // Last col: Gain Reduction (top-down amber/rose).
        let gr_x = rect.left() + pad + (active_ch as f32 + 1.0) * (bar_w + col_gap);
        let gr_rect = Rect::from_min_size(Pos2::new(gr_x, top_y), egui::vec2(bar_w, bar_h));
        p.rect_filled(gr_rect, CornerRadius::same(3), Color32::from_rgb(24, 28, 38));
        let gr_frac = (telemetry.gain_reduction_db.abs() / 24.0).clamp(0.0, 1.0);
        if gr_frac > 0.005 {
            let fill = Rect::from_min_size(
                Pos2::new(gr_x, top_y),
                egui::vec2(bar_w, bar_h * gr_frac),
            );
            p.rect_filled(fill, CornerRadius::same(3), ACCENT_AMBER);
        }
        p.text(
            Pos2::new(gr_x + bar_w * 0.5, rect.bottom() - 8.0),
            Align2::CENTER_CENTER,
            "GR",
            FontId::proportional(9.5),
            ACCENT_AMBER,
        );

        ui.add_space(6.0);
        let out_max = telemetry.output_peak_db[..active_ch]
            .iter()
            .copied()
            .fold(-96.0_f32, f32::max);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("Peak: {out_max:+.1} dB"))
                    .size(11.5)
                    .color(if out_max > -0.2 { ACCENT_ROSE } else { TEXT_PRIMARY }),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("GR: -{:.1} dB", telemetry.gain_reduction_db.abs()))
                        .size(11.5)
                        .color(ACCENT_AMBER),
                );
            });
        });
    });

    ui.add_space(10.0);

    // Signal Chain Order Card (reorderable DSP stages).
    card_frame().show(ui, |ui| {
        ui.label(RichText::new("SIGNAL CHAIN ORDER").size(12.0).strong().color(ACCENT_CYAN));
        ui.label(
            RichText::new("Audio flows top to bottom in 64-bit float")
                .size(10.5)
                .color(TEXT_MUTED),
        );
        ui.add_space(6.0);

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

            egui::Frame::NONE
                .fill(BG_DEEP)
                .stroke(Stroke::new(
                    1.0,
                    if active {
                        Color32::from_rgba_unmultiplied(52, 211, 153, 90)
                    } else {
                        BORDER_SUBTLE
                    },
                ))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let dot_color = if active { ACCENT_EMERALD } else { TEXT_MUTED };
                        ui.label(RichText::new("●").size(10.0).color(dot_color));
                        ui.label(
                            RichText::new(short_stage_label(stage))
                                .size(11.5)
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
            ui.add_space(3.0);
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

fn db_to_norm(db: f32) -> f32 {
    ((db + 60.0) / 60.0).clamp(0.0, 1.0)
}

fn draw_vertical_meter(
    p: &egui::Painter,
    x: f32,
    top_y: f32,
    width: f32,
    height: f32,
    db: f32,
    label: &str,
    color: Color32,
) {
    let bg = Rect::from_min_size(Pos2::new(x, top_y), egui::vec2(width, height));
    p.rect_filled(bg, CornerRadius::same(3), Color32::from_rgb(24, 28, 38));

    let norm = db_to_norm(db);
    if norm > 0.005 {
        let h = height * norm;
        let fg = Rect::from_min_size(Pos2::new(x, top_y + height - h), egui::vec2(width, h));
        p.rect_filled(fg, CornerRadius::same(3), color);
    }

    p.text(
        Pos2::new(x + width * 0.5, top_y + height + 10.0),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(9.5),
        TEXT_MUTED,
    );
}
