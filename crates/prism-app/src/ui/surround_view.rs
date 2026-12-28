use egui::{Align2, Color32, CornerRadius, FontId, Pos2, RichText, Sense, Stroke, StrokeKind, Ui};
use prism_core::ipc::TelemetrySnapshot;
use prism_core::{ChannelTrim, PrismPaths, SurroundConfig, SurroundMode, CHANNEL_NAMES_7_1};

use crate::theme::{
    acrylic_card, status_pill, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_MAGENTA,
    ACCENT_ROSE, ACCENT_VIOLET, BG_DEEP, BORDER_SUBTLE, GLASS_RECESSED, TEXT_MUTED, TEXT_PRIMARY,
};
use crate::widgets::{fluent_toggle, labeled_knob};

#[derive(Default)]
pub struct SurroundViewState {
    pub status_msg: Option<String>,
}

pub fn show_surround_view(
    ui: &mut Ui,
    sur: &mut SurroundConfig,
    telemetry: &TelemetrySnapshot,
    paths: &PrismPaths,
    state: &mut SurroundViewState,
) -> bool {
    let mut changed = false;

    acrylic_card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if fluent_toggle(ui, &mut sur.enabled, ACCENT_CYAN).changed() {
                changed = true;
            }
            ui.label(
                RichText::new("5.1 / 7.1 SURROUND & SPATIAL ENGINE ACTIVE")
                    .strong()
                    .size(13.0)
                    .color(if sur.enabled { TEXT_PRIMARY } else { TEXT_MUTED }),
            );
            status_pill(
                ui,
                sur.mode.label(),
                if sur.enabled { ACCENT_CYAN } else { TEXT_MUTED },
            );
        });

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            for mode in SurroundMode::ALL {
                if ui.selectable_value(&mut sur.mode, mode, mode.label()).changed() {
                    changed = true;
                }
            }
        });
    });

    ui.add_space(8.0);

    ui.columns(2, |cols| {
        // Left: Top-Down 7.1 Speaker Soundstage Radar.
        acrylic_card(&mut cols[0], |ui| {
            ui.label(
                RichText::new("7.1 SOUNDSTAGE MONITOR")
                    .size(11.5)
                    .strong()
                    .color(ACCENT_CYAN),
            );
            ui.add_space(6.0);
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 252.0), Sense::hover());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, CornerRadius::same(8), GLASS_RECESSED);
            p.rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, BORDER_SUBTLE),
                StrokeKind::Inside,
            );

            let c = rect.center();
            let r = rect.width().min(rect.height()) * 0.37;

            for mult in [0.45_f32, 0.75, 1.0] {
                p.circle_stroke(
                    c,
                    r * mult,
                    Stroke::new(0.9, Color32::from_rgba_unmultiplied(148, 176, 220, 38)),
                );
            }

            // Subtle listener head glow & icon at center.
            p.circle_filled(c, 22.0, Color32::from_rgba_unmultiplied(56, 204, 255, 18));
            p.circle_filled(c, 13.0, Color32::from_rgb(28, 38, 58));
            p.circle_stroke(c, 13.0, Stroke::new(1.6, ACCENT_CYAN));
            p.line_segment(
                [Pos2::new(c.x, c.y - 13.0), Pos2::new(c.x, c.y - 22.0)],
                Stroke::new(2.0, ACCENT_CYAN),
            );

            let speakers: [(usize, f32, f32); 8] = [
                (0, -30.0, 1.0),  // FL
                (1, 30.0, 1.0),   // FR
                (2, 0.0, 1.0),    // FC
                (3, 18.0, 0.65),  // LFE
                (4, -145.0, 1.0), // BL
                (5, 145.0, 1.0),  // BR
                (6, -90.0, 1.0),  // SL
                (7, 90.0, 1.0),   // SR
            ];

            for (idx, deg, radius_mult) in speakers {
                let rad = deg.to_radians();
                let pos = Pos2::new(
                    c.x + rad.sin() * r * radius_mult,
                    c.y - rad.cos() * r * radius_mult,
                );
                let trim = sur.channels[idx];
                let peak_db = telemetry.output_peak_db[idx];
                let activity = ((peak_db + 54.0) / 54.0).clamp(0.0, 1.0);

                if !trim.mute && activity > 0.05 {
                    let halo_r = 14.0 + activity * 16.0;
                    let halo_col = if idx == 3 { ACCENT_VIOLET } else { ACCENT_CYAN };
                    p.circle_filled(
                        pos,
                        halo_r,
                        Color32::from_rgba_unmultiplied(
                            halo_col.r(),
                            halo_col.g(),
                            halo_col.b(),
                            (activity * 95.0) as u8,
                        ),
                    );
                }

                let node_color = if trim.mute {
                    ACCENT_ROSE
                } else if idx == 3 {
                    ACCENT_VIOLET
                } else if sur.enabled {
                    ACCENT_EMERALD
                } else {
                    TEXT_MUTED
                };
                p.circle_filled(pos, 13.5, BG_DEEP);
                p.circle_stroke(pos, 13.5, Stroke::new(1.8, node_color));
                p.text(
                    pos,
                    Align2::CENTER_CENTER,
                    CHANNEL_NAMES_7_1[idx],
                    FontId::proportional(9.5),
                    if trim.mute { ACCENT_ROSE } else { TEXT_PRIMARY },
                );
            }
        });

        // Right: 4 Rotary Spatial Dials + HeSuVi HRIR + LR4 Bass Management.
        acrylic_card(&mut cols[1], |ui| {
            ui.label(
                RichText::new("SPATIAL & BASS MANAGEMENT")
                    .size(11.5)
                    .strong()
                    .color(ACCENT_CYAN),
            );
            ui.add_space(8.0);

            ui.columns(4, |knobs| {
                let mut amb = sur.room_ambience * 100.0;
                if labeled_knob(
                    &mut knobs[0],
                    "sur_amb_knob",
                    "AMBIENCE",
                    format!("{amb:.0}%"),
                    &mut amb,
                    0.0..=100.0,
                    25.0,
                    false,
                    ACCENT_CYAN,
                    ACCENT_VIOLET,
                ) {
                    sur.room_ambience = amb / 100.0;
                    changed = true;
                }

                let mut width = sur.spatial_width * 100.0;
                if labeled_knob(
                    &mut knobs[1],
                    "sur_width_knob",
                    "WIDTH",
                    format!("{width:.0}%"),
                    &mut width,
                    0.0..=150.0,
                    100.0,
                    false,
                    ACCENT_CYAN,
                    ACCENT_MAGENTA,
                ) {
                    sur.spatial_width = width / 100.0;
                    changed = true;
                }

                let mut cen = sur.center_extract * 100.0;
                if labeled_knob(
                    &mut knobs[2],
                    "sur_cen_knob",
                    "CENTER",
                    format!("{cen:.0}%"),
                    &mut cen,
                    0.0..=100.0,
                    65.0,
                    false,
                    ACCENT_AMBER,
                    ACCENT_CYAN,
                ) {
                    sur.center_extract = cen / 100.0;
                    changed = true;
                }

                let mut cf = sur.crossfeed_strength * 100.0;
                if labeled_knob(
                    &mut knobs[3],
                    "sur_cf_knob",
                    "CROSSFEED",
                    format!("{cf:.0}%"),
                    &mut cf,
                    0.0..=100.0,
                    45.0,
                    false,
                    ACCENT_VIOLET,
                    ACCENT_CYAN,
                ) {
                    sur.crossfeed_strength = cf / 100.0;
                    changed = true;
                }
            });

            ui.add_space(6.0);
            ui.separator();

            ui.horizontal_wrapped(|ui| {
                if ui.button("Load HeSuVi 14-ch HRIR (.wav)").clicked() {
                    if let Some(src) = rfd::FileDialog::new()
                        .add_filter("HeSuVi 14-ch HRIR WAV", &["wav"])
                        .pick_file()
                    {
                        match paths.stage_ir_file(&src) {
                            Ok(staged) => {
                                sur.hrir_wav_path = Some(staged);
                                sur.mode = SurroundMode::BinauralHrtf;
                                sur.enabled = true;
                                state.status_msg = Some("Loaded custom HeSuVi HRIR.".into());
                                changed = true;
                            }
                            Err(e) => {
                                state.status_msg = Some(format!("Failed to stage HRIR: {e}"));
                            }
                        }
                    }
                }
                if sur.hrir_wav_path.is_some() && ui.button("Use Built-in HRTF").clicked() {
                    sur.hrir_wav_path = None;
                    state.status_msg = Some("Switched to built-in parametric 7.1 HRTF.".into());
                    changed = true;
                }
            });
            let hrir_label = sur
                .hrir_wav_path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| format!("Custom HRIR: {}", n.to_string_lossy()))
                .unwrap_or_else(|| "HRTF: Built-in High-Fidelity Parametric 7.1".into());
            ui.label(RichText::new(hrir_label).size(11.0).color(TEXT_MUTED));

            ui.separator();

            ui.horizontal(|ui| {
                if fluent_toggle(ui, &mut sur.lfe_bass_management, ACCENT_VIOLET).changed() {
                    changed = true;
                }
                ui.label(
                    RichText::new("Linkwitz-Riley 24 dB/oct LFE Bass Management")
                        .size(11.5)
                        .strong(),
                );
            });
            ui.add_enabled_ui(sur.lfe_bass_management, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Crossover:").size(11.5).color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::Slider::new(&mut sur.lfe_crossover_hz, 40.0..=200.0)
                                .suffix(" Hz")
                                .fixed_decimals(0),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("LFE Trim:").size(11.5).color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::Slider::new(&mut sur.lfe_gain_db, -12.0..=12.0)
                                .suffix(" dB")
                                .fixed_decimals(1),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                });
            });

            if let Some(ref msg) = state.status_msg {
                ui.label(RichText::new(msg).size(11.5).color(ACCENT_AMBER));
            }
        });
    });

    ui.add_space(8.0);

    // Per-speaker room calibration matrix.
    acrylic_card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("PER-SPEAKER ROOM CALIBRATION (GAIN • TIME ALIGNMENT • PHASE)")
                    .size(11.5)
                    .strong()
                    .color(ACCENT_CYAN),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Reset All Speakers").clicked() {
                    sur.channels = [ChannelTrim::default(); 8];
                    changed = true;
                }
            });
        });
        ui.add_space(6.0);

        egui::Grid::new("speaker_cal_grid")
            .num_columns(6)
            .spacing([12.0, 6.0])
            .striped(true)
            .show(ui, |ui| {
                ui.label(RichText::new("Channel").strong().color(TEXT_MUTED));
                ui.label(RichText::new("Gain (dB)").strong().color(TEXT_MUTED));
                ui.label(RichText::new("Delay (ms)").strong().color(TEXT_MUTED));
                ui.label(RichText::new("Distance Equiv.").strong().color(TEXT_MUTED));
                ui.label(RichText::new("Phase").strong().color(TEXT_MUTED));
                ui.label(RichText::new("Mute").strong().color(TEXT_MUTED));
                ui.end_row();

                for idx in 0..8 {
                    let trim = &mut sur.channels[idx];
                    ui.label(RichText::new(CHANNEL_NAMES_7_1[idx]).strong());

                    if ui
                        .add(
                            egui::Slider::new(&mut trim.gain_db, -18.0..=12.0)
                                .suffix(" dB")
                                .fixed_decimals(1),
                        )
                        .changed()
                    {
                        changed = true;
                    }

                    if ui
                        .add(
                            egui::Slider::new(&mut trim.delay_ms, 0.0..=50.0)
                                .suffix(" ms")
                                .fixed_decimals(2),
                        )
                        .changed()
                    {
                        changed = true;
                    }

                    let meters = trim.delay_ms * 0.343;
                    let feet = meters * 3.28084;
                    ui.label(
                        RichText::new(format!("{meters:.2} m ({feet:.1} ft)"))
                            .size(11.5)
                            .color(TEXT_MUTED),
                    );

                    if ui.checkbox(&mut trim.invert_phase, "Ø 180°").changed() {
                        changed = true;
                    }
                    if ui.checkbox(&mut trim.mute, "Mute").changed() {
                        changed = true;
                    }
                    ui.end_row();
                }
            });
    });

    changed
}
