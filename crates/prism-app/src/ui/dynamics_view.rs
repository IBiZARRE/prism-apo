use egui::{Color32, CornerRadius, Pos2, RichText, Sense, Shape, Stroke, StrokeKind, Ui};
use prism_core::ipc::TelemetrySnapshot;
use prism_core::DynamicsConfig;

use crate::theme::{
    card_frame, status_pill, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_ROSE, BG_DEEP,
    BORDER_SUBTLE, TEXT_MUTED,
};

pub fn show_dynamics_view(
    ui: &mut Ui,
    dyn_cfg: &mut DynamicsConfig,
    telemetry: &TelemetrySnapshot,
) -> bool {
    let mut changed = false;

    ui.columns(2, |cols| {
        // Left Column: Soft-Knee Mastering Compressor + Transfer Curve.
        card_frame().show(&mut cols[0], |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(
                        &mut dyn_cfg.compressor_enabled,
                        RichText::new("Multichannel Studio Compressor").strong().size(14.0),
                    )
                    .changed()
                {
                    changed = true;
                }
                if dyn_cfg.compressor_enabled {
                    status_pill(ui, "Active", ACCENT_EMERALD);
                }
            });
            ui.add_space(8.0);

            // Transfer Curve Visualization (-48..0 dB input vs output).
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 170.0), Sense::hover());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, CornerRadius::same(8), BG_DEEP);
            p.rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, BORDER_SUBTLE),
                StrokeKind::Inside,
            );
            let plot = rect.shrink(12.0);

            // Unity 1:1 reference line.
            p.line_segment(
                [Pos2::new(plot.left(), plot.bottom()), Pos2::new(plot.right(), plot.top())],
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(148, 163, 184, 55)),
            );

            // Compression transfer curve.
            let mut pts = Vec::with_capacity(65);
            for i in 0..=64 {
                let in_db = -48.0 + (i as f64 / 64.0) * 48.0;
                let out_db = eval_comp_transfer(dyn_cfg, in_db).clamp(-48.0, 0.0);
                let x = plot.left() + ((in_db + 48.0) / 48.0) as f32 * plot.width();
                let y = plot.bottom() - ((out_db + 48.0) / 48.0) as f32 * plot.height();
                pts.push(Pos2::new(x, y));
            }
            p.add(Shape::line(
                pts,
                Stroke::new(
                    2.2,
                    if dyn_cfg.compressor_enabled {
                        ACCENT_CYAN
                    } else {
                        TEXT_MUTED
                    },
                ),
            ));

            // Limiter ceiling line.
            if dyn_cfg.limiter_enabled {
                let cy = plot.bottom()
                    - ((dyn_cfg.limiter_ceiling_db + 48.0) / 48.0).clamp(0.0, 1.0) as f32
                        * plot.height();
                p.line_segment(
                    [Pos2::new(plot.left(), cy), Pos2::new(plot.right(), cy)],
                    Stroke::new(1.3, ACCENT_ROSE),
                );
            }

            ui.add_space(8.0);
            egui::Grid::new("comp_grid")
                .num_columns(2)
                .spacing([14.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Threshold:");
                    if ui
                        .add(
                            egui::Slider::new(&mut dyn_cfg.comp_threshold_db, -48.0..=0.0)
                                .suffix(" dB")
                                .fixed_decimals(1),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();

                    ui.label("Ratio:");
                    if ui
                        .add(
                            egui::Slider::new(&mut dyn_cfg.comp_ratio, 1.0..=20.0)
                                .suffix(":1")
                                .fixed_decimals(1),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();

                    ui.label("Attack:");
                    if ui
                        .add(
                            egui::Slider::new(&mut dyn_cfg.comp_attack_ms, 0.5..=100.0)
                                .suffix(" ms")
                                .fixed_decimals(1),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();

                    ui.label("Release:");
                    if ui
                        .add(
                            egui::Slider::new(&mut dyn_cfg.comp_release_ms, 10.0..=1000.0)
                                .suffix(" ms")
                                .fixed_decimals(0),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();

                    ui.label("Soft Knee:");
                    if ui
                        .add(
                            egui::Slider::new(&mut dyn_cfg.comp_knee_db, 0.0..=24.0)
                                .suffix(" dB")
                                .fixed_decimals(1),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();

                    ui.label("Makeup Gain:");
                    if ui
                        .add(
                            egui::Slider::new(&mut dyn_cfg.comp_makeup_db, -6.0..=24.0)
                                .suffix(" dB")
                                .fixed_decimals(1),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });
        });

        // Right Column: 4x True-Peak Lookahead Brickwall Limiter + Soft Clipper.
        cols[1].vertical(|ui| {
            card_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .checkbox(
                            &mut dyn_cfg.limiter_enabled,
                            RichText::new("True-Peak Lookahead Brickwall Limiter")
                                .strong()
                                .size(14.0),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    if dyn_cfg.limiter_enabled {
                        status_pill(ui, "Clipping Protection ON", ACCENT_EMERALD);
                    }
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Transparent lookahead limiter with 4x Catmull-Rom inter-sample true-peak detection so EQ boosts, bass management, and loud mixes never clip Windows audio output.",
                    )
                    .size(11.5)
                    .color(TEXT_MUTED),
                );
                ui.add_space(8.0);

                egui::Grid::new("limiter_grid")
                    .num_columns(2)
                    .spacing([14.0, 8.0])
                    .show(ui, |ui| {
                        ui.label("Output Ceiling:");
                        if ui
                            .add(
                                egui::Slider::new(&mut dyn_cfg.limiter_ceiling_db, -6.0..=-0.1)
                                    .suffix(" dBTP")
                                    .fixed_decimals(2),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();

                        ui.label("Release:");
                        if ui
                            .add(
                                egui::Slider::new(&mut dyn_cfg.limiter_release_ms, 10.0..=500.0)
                                    .suffix(" ms")
                                    .fixed_decimals(0),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();

                        ui.label("Lookahead:");
                        if ui
                            .add(
                                egui::Slider::new(&mut dyn_cfg.limiter_lookahead_ms, 0.5..=5.0)
                                    .suffix(" ms")
                                    .fixed_decimals(1),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();

                        ui.label("Oversampling:");
                        if ui
                            .checkbox(
                                &mut dyn_cfg.limiter_true_peak_4x,
                                "4x True-Peak Inter-Sample Detection",
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();
                    });

                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!(
                        "Live Total Gain Reduction: -{:.2} dB",
                        telemetry.gain_reduction_db.abs()
                    ))
                    .strong()
                    .color(ACCENT_AMBER),
                );
            });

            ui.add_space(8.0);

            card_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .checkbox(
                            &mut dyn_cfg.soft_clip_enabled,
                            RichText::new("Analog Soft Clipper (Warm Tanh Saturation)")
                                .strong()
                                .size(13.5),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("Drive:");
                    if ui
                        .add_enabled(
                            dyn_cfg.soft_clip_enabled,
                            egui::Slider::new(&mut dyn_cfg.soft_clip_drive_db, 0.0..=18.0)
                                .suffix(" dB")
                                .fixed_decimals(1),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                });
            });
        });
    });

    changed
}

fn eval_comp_transfer(cfg: &DynamicsConfig, in_db: f64) -> f64 {
    if !cfg.compressor_enabled {
        return in_db;
    }
    let t = cfg.comp_threshold_db;
    let r = cfg.comp_ratio.max(1.0);
    let k = cfg.comp_knee_db.max(0.0);
    let over = in_db - t;
    let gr = if k <= 0.01 {
        if over > 0.0 {
            over * (1.0 - 1.0 / r)
        } else {
            0.0
        }
    } else if over <= -k * 0.5 {
        0.0
    } else if over >= k * 0.5 {
        over * (1.0 - 1.0 / r)
    } else {
        let x = over + k * 0.5;
        (1.0 - 1.0 / r) * (x * x) / (2.0 * k)
    };
    in_db - gr + cfg.comp_makeup_db
}
