use egui::{Align2, Color32, CornerRadius, FontId, Pos2, RichText, Sense, Stroke, StrokeKind, Ui};
use prism_core::ipc::TelemetrySnapshot;
use prism_core::{ChannelTrim, PrismPaths, SurroundConfig, SurroundMode, CHANNEL_NAMES_7_1};

use crate::theme::{
    card_frame, status_pill, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_INDIGO, ACCENT_ROSE,
    BG_DEEP, BORDER_SUBTLE, TEXT_MUTED, TEXT_PRIMARY,
};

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

    card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(
                    &mut sur.enabled,
                    RichText::new("5.1 / 7.1 Surround & Spatial Engine Active")
                        .strong()
                        .size(14.0),
                )
                .changed()
            {
                changed = true;
            }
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

    // Two-column layout: 7.1 Room Radar Visualization + Spatial Parameters.
    ui.columns(2, |cols| {
        // Left: Top-Down 7.1 Speaker Soundstage Radar.
        card_frame().show(&mut cols[0], |ui| {
            ui.label(
                RichText::new("7.1 SOUNDSTAGE MONITOR")
                    .size(12.0)
                    .strong()
                    .color(ACCENT_CYAN),
            );
            ui.add_space(4.0);
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 240.0), Sense::hover());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, CornerRadius::same(8), BG_DEEP);
            p.rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, BORDER_SUBTLE),
                StrokeKind::Inside,
            );

            let c = rect.center();
            let r = rect.width().min(rect.height()) * 0.37;

            // Concentric acoustic distance rings.
            for mult in [0.45_f32, 0.75, 1.0] {
                p.circle_stroke(
                    c,
                    r * mult,
                    Stroke::new(0.8, Color32::from_rgba_unmultiplied(148, 163, 184, 35)),
                );
            }

            // Listener head icon at center.
            p.circle_filled(c, 13.0, Color32::from_rgb(35, 44, 64));
            p.circle_stroke(c, 13.0, Stroke::new(1.5, ACCENT_CYAN));
            p.line_segment(
                [Pos2::new(c.x, c.y - 13.0), Pos2::new(c.x, c.y - 21.0)],
                Stroke::new(2.0, ACCENT_CYAN),
            );

            // Standard 7.1 speaker azimuth angles (degrees, 0 = straight ahead, clockwise).
            let speakers: [(usize, f32, f32); 8] = [
                (0, -30.0, 1.0),  // FL
                (1, 30.0, 1.0),   // FR
                (2, 0.0, 1.0),    // FC
                (3, 18.0, 0.66),  // LFE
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
                    let halo_r = 14.0 + activity * 14.0;
                    p.circle_filled(
                        pos,
                        halo_r,
                        Color32::from_rgba_unmultiplied(
                            56,
                            189,
                            248,
                            (activity * 90.0) as u8,
                        ),
                    );
                }

                let node_color = if trim.mute {
                    ACCENT_ROSE
                } else if idx == 3 {
                    ACCENT_INDIGO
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

        // Right: Mode-specific Spatial & Bass Management Controls.
        card_frame().show(&mut cols[1], |ui| {
            ui.label(
                RichText::new("SPATIAL & BASS MANAGEMENT")
                    .size(12.0)
                    .strong()
                    .color(ACCENT_CYAN),
            );
            ui.add_space(6.0);

            egui::Grid::new("surround_controls_grid")
                .num_columns(2)
                .spacing([14.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Room Ambience:");
                    let mut amb_pct = sur.room_ambience * 100.0;
                    if ui
                        .add(
                            egui::Slider::new(&mut amb_pct, 0.0..=100.0)
                                .suffix("%")
                                .fixed_decimals(0),
                        )
                        .changed()
                    {
                        sur.room_ambience = amb_pct / 100.0;
                        changed = true;
                    }
                    ui.end_row();

                    ui.label("Spatial Width:");
                    let mut width_pct = sur.spatial_width * 100.0;
                    if ui
                        .add(
                            egui::Slider::new(&mut width_pct, 0.0..=150.0)
                                .suffix("%")
                                .fixed_decimals(0),
                        )
                        .changed()
                    {
                        sur.spatial_width = width_pct / 100.0;
                        changed = true;
                    }
                    ui.end_row();

                    ui.label("Center Extraction:");
                    let mut cen_pct = sur.center_extract * 100.0;
                    if ui
                        .add(
                            egui::Slider::new(&mut cen_pct, 0.0..=100.0)
                                .suffix("%")
                                .fixed_decimals(0),
                        )
                        .changed()
                    {
                        sur.center_extract = cen_pct / 100.0;
                        changed = true;
                    }
                    ui.end_row();

                    ui.label("BS2B Crossfeed:");
                    let mut cf_pct = sur.crossfeed_strength * 100.0;
                    if ui
                        .add(
                            egui::Slider::new(&mut cf_pct, 0.0..=100.0)
                                .suffix("%")
                                .fixed_decimals(0),
                        )
                        .changed()
                    {
                        sur.crossfeed_strength = cf_pct / 100.0;
                        changed = true;
                    }
                    ui.end_row();
                });

            ui.separator();

            // External HeSuVi 14-channel HRIR override for Binaural mode.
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
            ui.label(RichText::new(hrir_label).size(11.5).color(TEXT_MUTED));

            ui.separator();

            // Linkwitz-Riley 4th-Order LFE Bass Management.
            if ui
                .checkbox(
                    &mut sur.lfe_bass_management,
                    RichText::new("Linkwitz-Riley 24 dB/oct LFE Bass Management").strong(),
                )
                .changed()
            {
                changed = true;
            }
            ui.add_enabled_ui(sur.lfe_bass_management, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Crossover:");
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
                    ui.label("LFE Trim:");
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

    // Per-speaker calibration table (Gain, Acoustic Distance Delay, Phase, Mute).
    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("PER-SPEAKER ROOM CALIBRATION (GAIN • TIME ALIGNMENT • PHASE)")
                    .size(12.0)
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

                    // Speed of sound ~ 343 m/s (0.343 m/ms, 1.125 ft/ms).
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
