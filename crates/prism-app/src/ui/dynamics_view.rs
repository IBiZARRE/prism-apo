use egui::{Color32, CornerRadius, Pos2, RichText, Sense, Shape, Stroke, StrokeKind, Ui};
use prism_core::ipc::TelemetrySnapshot;
use prism_core::DynamicsConfig;

use crate::theme::{
    acrylic_card, lerp_color, status_pill, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD,
    ACCENT_MAGENTA, ACCENT_ROSE, ACCENT_VIOLET, BORDER_SUBTLE, GLASS_RECESSED, TEXT_MUTED,
    TEXT_PRIMARY,
};
use crate::widgets::{fluent_toggle, labeled_knob};

pub fn show_dynamics_view(
    ui: &mut Ui,
    dyn_cfg: &mut DynamicsConfig,
    telemetry: &TelemetrySnapshot,
) -> bool {
    let mut changed = false;

    ui.columns(2, |cols| {
        // Left Column: Soft-Knee Mastering Compressor + Luminous Transfer Curve + 6 Rotary Knobs.
        acrylic_card(&mut cols[0], |ui| {
            ui.horizontal(|ui| {
                if fluent_toggle(ui, &mut dyn_cfg.compressor_enabled, ACCENT_CYAN).changed() {
                    changed = true;
                }
                ui.label(
                    RichText::new("MULTICHANNEL STUDIO COMPRESSOR")
                        .strong()
                        .size(12.5)
                        .color(if dyn_cfg.compressor_enabled {
                            TEXT_PRIMARY
                        } else {
                            TEXT_MUTED
                        }),
                );
                if dyn_cfg.compressor_enabled {
                    status_pill(ui, "Active", ACCENT_EMERALD);
                }
            });
            ui.add_space(8.0);

            // Recessed Glass Transfer Curve (-48..0 dB input vs output).
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 175.0), Sense::hover());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, CornerRadius::same(8), GLASS_RECESSED);
            p.rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, BORDER_SUBTLE),
                StrokeKind::Inside,
            );
            let plot = rect.shrink(14.0);

            // Grid ticks (-36, -24, -12 dB).
            for &db in &[-36.0_f32, -24.0, -12.0] {
                let frac = (db + 48.0) / 48.0;
                let x = plot.left() + frac * plot.width();
                let y = plot.bottom() - frac * plot.height();
                p.line_segment(
                    [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())],
                    Stroke::new(0.7, Color32::from_rgba_unmultiplied(148, 176, 220, 26)),
                );
                p.line_segment(
                    [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
                    Stroke::new(0.7, Color32::from_rgba_unmultiplied(148, 176, 220, 26)),
                );
            }

            // Unity 1:1 reference line.
            p.line_segment(
                [Pos2::new(plot.left(), plot.bottom()), Pos2::new(plot.right(), plot.top())],
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(148, 176, 220, 62)),
            );

            // Glowing Cyan -> Violet Compression transfer curve.
            let mut pts = Vec::with_capacity(65);
            for i in 0..=64 {
                let in_db = -48.0 + (i as f64 / 64.0) * 48.0;
                let out_db = eval_comp_transfer(dyn_cfg, in_db).clamp(-48.0, 0.0);
                let x = plot.left() + ((in_db + 48.0) / 48.0) as f32 * plot.width();
                let y = plot.bottom() - ((out_db + 48.0) / 48.0) as f32 * plot.height();
                pts.push(Pos2::new(x, y));
            }
            if dyn_cfg.compressor_enabled {
                for i in 0..pts.len() - 1 {
                    let t = i as f32 / (pts.len() - 1) as f32;
                    let col = lerp_color(ACCENT_CYAN, ACCENT_VIOLET, t);
                    let seg = [pts[i], pts[i + 1]];
                    p.line_segment(
                        seg,
                        Stroke::new(5.0, Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 40)),
                    );
                    p.line_segment(seg, Stroke::new(2.2, col));
                }
            } else {
                p.add(Shape::line(pts, Stroke::new(1.6, TEXT_MUTED)));
            }

            // Limiter ceiling line.
            if dyn_cfg.limiter_enabled {
                let cy = plot.bottom()
                    - ((dyn_cfg.limiter_ceiling_db + 48.0) / 48.0).clamp(0.0, 1.0) as f32
                        * plot.height();
                p.line_segment(
                    [Pos2::new(plot.left(), cy), Pos2::new(plot.right(), cy)],
                    Stroke::new(1.4, ACCENT_ROSE),
                );
            }

            ui.add_space(12.0);

            // Two neat rows of 3 glowing machined rotary knobs.
            ui.columns(3, |knobs| {
                if labeled_knob(
                    &mut knobs[0],
                    "comp_thresh_knob",
                    "THRESHOLD",
                    format!("{:.1} dB", dyn_cfg.comp_threshold_db),
                    &mut dyn_cfg.comp_threshold_db,
                    -48.0..=0.0,
                    -18.0,
                    false,
                    ACCENT_CYAN,
                    ACCENT_VIOLET,
                ) {
                    changed = true;
                }
                if labeled_knob(
                    &mut knobs[1],
                    "comp_ratio_knob",
                    "RATIO",
                    format!("{:.1}:1", dyn_cfg.comp_ratio),
                    &mut dyn_cfg.comp_ratio,
                    1.0..=20.0,
                    2.5,
                    true,
                    ACCENT_CYAN,
                    ACCENT_MAGENTA,
                ) {
                    changed = true;
                }
                if labeled_knob(
                    &mut knobs[2],
                    "comp_knee_knob",
                    "SOFT KNEE",
                    format!("{:.1} dB", dyn_cfg.comp_knee_db),
                    &mut dyn_cfg.comp_knee_db,
                    0.0..=24.0,
                    6.0,
                    false,
                    ACCENT_VIOLET,
                    ACCENT_CYAN,
                ) {
                    changed = true;
                }
            });

            ui.add_space(10.0);

            ui.columns(3, |knobs| {
                if labeled_knob(
                    &mut knobs[0],
                    "comp_atk_knob",
                    "ATTACK",
                    format!("{:.1} ms", dyn_cfg.comp_attack_ms),
                    &mut dyn_cfg.comp_attack_ms,
                    0.5..=100.0,
                    10.0,
                    true,
                    ACCENT_AMBER,
                    ACCENT_CYAN,
                ) {
                    changed = true;
                }
                if labeled_knob(
                    &mut knobs[1],
                    "comp_rel_knob",
                    "RELEASE",
                    format!("{:.0} ms", dyn_cfg.comp_release_ms),
                    &mut dyn_cfg.comp_release_ms,
                    10.0..=1000.0,
                    120.0,
                    true,
                    ACCENT_AMBER,
                    ACCENT_VIOLET,
                ) {
                    changed = true;
                }
                if labeled_knob(
                    &mut knobs[2],
                    "comp_makeup_knob",
                    "MAKEUP",
                    format!("{:+.1} dB", dyn_cfg.comp_makeup_db),
                    &mut dyn_cfg.comp_makeup_db,
                    -6.0..=24.0,
                    0.0,
                    false,
                    ACCENT_EMERALD,
                    ACCENT_CYAN,
                ) {
                    changed = true;
                }
            });
        });

        // Right Column: 4x True-Peak Lookahead Brickwall Limiter + Analog Soft Clipper.
        cols[1].vertical(|ui| {
            acrylic_card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if fluent_toggle(ui, &mut dyn_cfg.limiter_enabled, ACCENT_EMERALD).changed() {
                        changed = true;
                    }
                    ui.label(
                        RichText::new("TRUE-PEAK LOOKAHEAD LIMITER")
                            .strong()
                            .size(12.5)
                            .color(if dyn_cfg.limiter_enabled {
                                TEXT_PRIMARY
                            } else {
                                TEXT_MUTED
                            }),
                    );
                    if dyn_cfg.limiter_enabled {
                        status_pill(ui, "Clipping Protection ON", ACCENT_EMERALD);
                    }
                });
                ui.add_space(5.0);
                ui.label(
                    RichText::new(
                        "Transparent lookahead brickwall limiter with 4x Catmull-Rom inter-sample true-peak detection so EQ boosts, bass management, and loud mixes never clip Windows output.",
                    )
                    .size(11.5)
                    .color(TEXT_MUTED),
                );
                ui.add_space(12.0);

                ui.columns(3, |knobs| {
                    if labeled_knob(
                        &mut knobs[0],
                        "lim_ceil_knob",
                        "CEILING",
                        format!("{:.2} dBTP", dyn_cfg.limiter_ceiling_db),
                        &mut dyn_cfg.limiter_ceiling_db,
                        -6.0..=-0.1,
                        -0.3,
                        false,
                        ACCENT_ROSE,
                        ACCENT_AMBER,
                    ) {
                        changed = true;
                    }
                    if labeled_knob(
                        &mut knobs[1],
                        "lim_rel_knob",
                        "RELEASE",
                        format!("{:.0} ms", dyn_cfg.limiter_release_ms),
                        &mut dyn_cfg.limiter_release_ms,
                        10.0..=500.0,
                        60.0,
                        true,
                        ACCENT_CYAN,
                        ACCENT_VIOLET,
                    ) {
                        changed = true;
                    }
                    if labeled_knob(
                        &mut knobs[2],
                        "lim_look_knob",
                        "LOOKAHEAD",
                        format!("{:.1} ms", dyn_cfg.limiter_lookahead_ms),
                        &mut dyn_cfg.limiter_lookahead_ms,
                        0.5..=5.0,
                        2.5,
                        false,
                        ACCENT_VIOLET,
                        ACCENT_CYAN,
                    ) {
                        changed = true;
                    }
                });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if fluent_toggle(ui, &mut dyn_cfg.limiter_true_peak_4x, ACCENT_CYAN).changed() {
                        changed = true;
                    }
                    ui.label("4x Oversampled Inter-Sample True-Peak Detection");
                });

                ui.add_space(10.0);
                egui::Frame::NONE
                    .fill(GLASS_RECESSED)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!(
                                "Live Total Gain Reduction:  -{:.2} dB",
                                telemetry.gain_reduction_db.abs()
                            ))
                            .strong()
                            .color(ACCENT_AMBER),
                        );
                    });
            });

            ui.add_space(10.0);

            acrylic_card(ui, |ui| {
                ui.horizontal(|ui| {
                    if fluent_toggle(ui, &mut dyn_cfg.soft_clip_enabled, ACCENT_AMBER).changed() {
                        changed = true;
                    }
                    ui.label(
                        RichText::new("ANALOG SOFT CLIPPER (WARM TANH SATURATION)")
                            .strong()
                            .size(12.0)
                            .color(if dyn_cfg.soft_clip_enabled {
                                TEXT_PRIMARY
                            } else {
                                TEXT_MUTED
                            }),
                    );
                });
                ui.add_space(10.0);
                ui.horizontal_top(|ui| {
                    ui.allocate_ui(egui::vec2(108.0, 96.0), |ui| {
                        ui.add_enabled_ui(dyn_cfg.soft_clip_enabled, |ui| {
                            if labeled_knob(
                                ui,
                                "clip_drive_knob",
                                "DRIVE",
                                format!("{:+.1} dB", dyn_cfg.soft_clip_drive_db),
                                &mut dyn_cfg.soft_clip_drive_db,
                                0.0..=18.0,
                                0.0,
                                false,
                                ACCENT_AMBER,
                                ACCENT_ROSE,
                            ) {
                                changed = true;
                            }
                        });
                    });
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(
                                "Adds gentle harmonic saturation before the brickwall limiter for extra perceived punch without harsh digital clipping.",
                            )
                            .size(11.5)
                            .color(TEXT_MUTED),
                        );
                    });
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
