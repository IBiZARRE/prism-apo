use egui::{
    Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind,
    Ui,
};
use prism_core::eq_parser::{export_equalizer_apo, parse_equalizer_apo};
use prism_core::ipc::TelemetrySnapshot;
use prism_core::{ChannelTarget, EqBand, EqConfig, FilterType, SPECTRUM_BINS};
use prism_dsp::eq::{compute_auto_headroom_db, evaluate_eq_response_db};
use prism_dsp::Biquad;
use uuid::Uuid;

use crate::theme::{
    card_frame, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_INDIGO, ACCENT_ROSE, BG_DEEP,
    BORDER_SUBTLE, TEXT_MUTED, TEXT_PRIMARY,
};

const MIN_FREQ: f64 = 20.0;
const MAX_FREQ: f64 = 20_000.0;
const MIN_DB: f64 = -24.0;
const MAX_DB: f64 = 24.0;

#[derive(Default)]
pub struct EqViewState {
    pub selected_band: Option<Uuid>,
    pub dragging_band: Option<Uuid>,
    pub last_message: Option<String>,
}

pub fn show_eq_view(
    ui: &mut Ui,
    eq: &mut EqConfig,
    telemetry: &TelemetrySnapshot,
    state: &mut EqViewState,
) -> bool {
    let mut changed = false;
    let sr = f64::from(telemetry.sample_rate.max(44_100));

    // Top controls card.
    card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(&mut eq.enabled, RichText::new("Parametric EQ Active").strong().size(14.0))
                .changed()
            {
                changed = true;
            }
            ui.separator();

            ui.label("Preamp:");
            if ui
                .add(
                    egui::Slider::new(&mut eq.preamp_db, -24.0..=18.0)
                        .suffix(" dB")
                        .fixed_decimals(1),
                )
                .changed()
            {
                changed = true;
            }

            if ui
                .checkbox(&mut eq.auto_headroom, "Auto-Headroom")
                .on_hover_text("Automatically trims preamp by the maximum positive EQ peak so boosts never clip.")
                .changed()
            {
                changed = true;
            }

            let auto_cut = if eq.auto_headroom {
                compute_auto_headroom_db(eq, sr)
            } else {
                0.0
            };
            let eff = eq.preamp_db + auto_cut;
            ui.label(
                RichText::new(format!("Effective: {eff:+.1} dB"))
                    .size(12.0)
                    .color(if eff < -0.1 { ACCENT_EMERALD } else { TEXT_MUTED }),
            );
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("+ Add Band").clicked() {
                let band = EqBand::new(FilterType::Peaking, 1000.0, 0.0, 1.41);
                state.selected_band = Some(band.id);
                eq.bands.push(band);
                changed = true;
            }
            if ui.button("Import AutoEQ / Equalizer APO (.txt)").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Equalizer APO / AutoEQ", &["txt"])
                    .pick_file()
                {
                    match std::fs::read_to_string(&path) {
                        Ok(text) => {
                            let parsed = parse_equalizer_apo(&text);
                            if !parsed.bands.is_empty() {
                                eq.bands = parsed.bands;
                                if let Some(pre) = parsed.preamp_db {
                                    eq.preamp_db = pre;
                                }
                                eq.enabled = true;
                                state.selected_band = eq.bands.first().map(|b| b.id);
                                state.last_message = Some(format!(
                                    "Imported {} bands from {}",
                                    eq.bands.len(),
                                    path.file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_default()
                                ));
                                changed = true;
                            } else {
                                state.last_message =
                                    Some("No supported EQ filters found in selected file.".into());
                            }
                        }
                        Err(e) => {
                            state.last_message = Some(format!("Failed to read file: {e}"));
                        }
                    }
                }
            }
            if ui.button("Export Equalizer APO (.txt)").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Equalizer APO", &["txt"])
                    .set_file_name("prism_apo_eq.txt")
                    .save_file()
                {
                    let txt = export_equalizer_apo(eq);
                    match std::fs::write(&path, txt) {
                        Ok(()) => {
                            state.last_message = Some(format!("Exported EQ to {}", path.display()));
                        }
                        Err(e) => {
                            state.last_message = Some(format!("Export failed: {e}"));
                        }
                    }
                }
            }
            if ui.button("Flatten All Gains").clicked() {
                for b in &mut eq.bands {
                    b.gain_db = 0.0;
                }
                changed = true;
            }
            if let Some(ref msg) = state.last_message {
                ui.label(RichText::new(msg).size(11.5).color(ACCENT_CYAN));
            }
        });
    });

    ui.add_space(8.0);

    // Interactive EQ + Live RTA Graph Canvas.
    card_frame().show(ui, |ui| {
        let canvas_h = 280.0;
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), canvas_h),
            Sense::click_and_drag(),
        );
        let p = ui.painter_at(rect);

        p.rect_filled(rect, CornerRadius::same(8), BG_DEEP);
        p.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0, BORDER_SUBTLE),
            StrokeKind::Inside,
        );

        let plot = rect.shrink2(egui::vec2(38.0, 22.0));

        // Frequency grid lines (log scale).
        for &(freq, label) in &[
            (20.0, "20"),
            (50.0, "50"),
            (100.0, "100"),
            (200.0, "200"),
            (500.0, "500"),
            (1_000.0, "1k"),
            (2_000.0, "2k"),
            (5_000.0, "5k"),
            (10_000.0, "10k"),
            (20_000.0, "20k"),
        ] {
            let x = freq_to_x(freq, plot);
            p.line_segment(
                [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())],
                Stroke::new(0.8, Color32::from_rgba_unmultiplied(148, 163, 184, 30)),
            );
            p.text(
                Pos2::new(x, rect.bottom() - 9.0),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(10.0),
                TEXT_MUTED,
            );
        }

        // Gain dB grid lines.
        for &db in &[-18.0, -12.0, -6.0, 0.0, 6.0, 12.0, 18.0] {
            let y = db_to_y(db, plot);
            let stroke = if db == 0.0 {
                Stroke::new(1.2, Color32::from_rgba_unmultiplied(148, 163, 184, 90))
            } else {
                Stroke::new(0.8, Color32::from_rgba_unmultiplied(148, 163, 184, 28))
            };
            p.line_segment([Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)], stroke);
            p.text(
                Pos2::new(rect.left() + 18.0, y),
                Align2::CENTER_CENTER,
                format!("{db:+.0}"),
                FontId::proportional(9.5),
                TEXT_MUTED,
            );
        }

        // Live 64-band RTA spectrum fill behind the EQ curve.
        let mut rta_pts: Vec<Pos2> = Vec::with_capacity(SPECTRUM_BINS);
        for i in 0..SPECTRUM_BINS {
            let frac = i as f32 / (SPECTRUM_BINS - 1) as f32;
            let x = plot.left() + frac * plot.width();
            let norm = ((telemetry.spectrum_db[i] + 84.0) / 84.0).clamp(0.0, 1.0);
            let y = plot.bottom() - norm * plot.height();
            rta_pts.push(Pos2::new(x, y));
        }
        if rta_pts.len() >= 2 {
            for w in rta_pts.windows(2) {
                let bar_rect = Rect::from_min_max(
                    Pos2::new(w[0].x, w[0].y.min(w[1].y)),
                    Pos2::new(w[1].x, plot.bottom()),
                );
                p.rect_filled(
                    bar_rect,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(129, 140, 248, 28),
                );
            }
            p.add(Shape::line(
                rta_pts,
                Stroke::new(1.2, Color32::from_rgba_unmultiplied(129, 140, 248, 120)),
            ));
        }

        // Highlight selected individual band response.
        if let Some(sel_id) = state.selected_band {
            if let Some(band) = eq.bands.iter().find(|b| b.id == sel_id && b.enabled) {
                let bq = Biquad::design(band.filter_type, sr, band.freq_hz, band.gain_db, band.q);
                let steps = 140;
                let mut band_pts = Vec::with_capacity(steps + 1);
                for i in 0..=steps {
                    let t = i as f64 / steps as f64;
                    let freq = MIN_FREQ * (MAX_FREQ / MIN_FREQ).powf(t);
                    let db = bq.magnitude_db(freq, sr).clamp(MIN_DB, MAX_DB);
                    band_pts.push(Pos2::new(freq_to_x(freq, plot), db_to_y(db, plot)));
                }
                p.add(Shape::line(
                    band_pts,
                    Stroke::new(1.5, Color32::from_rgba_unmultiplied(251, 191, 36, 170)),
                ));
            }
        }

        // Combined EQ response curve.
        let steps = 200;
        let mut curve_pts = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = i as f64 / steps as f64;
            let freq = MIN_FREQ * (MAX_FREQ / MIN_FREQ).powf(t);
            let db = evaluate_eq_response_db(eq, freq, sr).clamp(MIN_DB, MAX_DB);
            curve_pts.push(Pos2::new(freq_to_x(freq, plot), db_to_y(db, plot)));
        }
        let curve_color = if eq.enabled { ACCENT_CYAN } else { TEXT_MUTED };
        p.add(Shape::line(
            curve_pts.clone(),
            Stroke::new(4.5, Color32::from_rgba_unmultiplied(56, 189, 248, 45)),
        ));
        p.add(Shape::line(curve_pts, Stroke::new(2.2, curve_color)));

        // Handle pointer interaction with band nodes.
        if response.double_clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                if plot.contains(pos) {
                    let f = x_to_freq(pos.x, plot);
                    let g = y_to_db(pos.y, plot);
                    let band = EqBand::new(FilterType::Peaking, f, g, 1.41);
                    state.selected_band = Some(band.id);
                    eq.bands.push(band);
                    changed = true;
                }
            }
        }

        if response.drag_started() {
            if let Some(pos) = response.interact_pointer_pos() {
                let mut best: Option<(Uuid, f32)> = None;
                for band in &eq.bands {
                    let bpos = band_pos(band, plot);
                    let d = bpos.distance(pos);
                    if d <= 18.0 && best.is_none_or(|(_, bd)| d < bd) {
                        best = Some((band.id, d));
                    }
                }
                if let Some((id, _)) = best {
                    state.selected_band = Some(id);
                    state.dragging_band = Some(id);
                }
            }
        }

        if response.dragged() {
            if let (Some(drag_id), Some(pos)) = (state.dragging_band, response.interact_pointer_pos())
            {
                if let Some(band) = eq.bands.iter_mut().find(|b| b.id == drag_id) {
                    band.freq_hz = x_to_freq(pos.x, plot).clamp(15.0, 22_000.0);
                    if band.filter_type.uses_gain() {
                        band.gain_db = y_to_db(pos.y, plot).clamp(-24.0, 24.0);
                    }
                    changed = true;
                }
            }
        }
        if response.drag_stopped() {
            state.dragging_band = None;
        }

        // Scroll wheel adjusts Q of selected band while hovering the graph.
        if response.hovered() {
            let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll_y.abs() > 0.5 {
                if let Some(sel_id) = state.selected_band {
                    if let Some(band) = eq.bands.iter_mut().find(|b| b.id == sel_id) {
                        let factor = if scroll_y > 0.0 { 1.08 } else { 0.92 };
                        band.q = (band.q * factor).clamp(0.15, 24.0);
                        changed = true;
                    }
                }
            }
        }

        // Draw draggable band handles.
        for (idx, band) in eq.bands.iter().enumerate() {
            let pos = band_pos(band, plot);
            let is_sel = state.selected_band == Some(band.id);
            let fill = if !band.enabled {
                Color32::from_rgb(75, 85, 99)
            } else if is_sel {
                ACCENT_AMBER
            } else {
                ACCENT_CYAN
            };
            if is_sel {
                p.circle_filled(
                    pos,
                    12.5,
                    Color32::from_rgba_unmultiplied(251, 191, 36, 48),
                );
            }
            p.circle_filled(pos, if is_sel { 8.5 } else { 7.0 }, fill);
            p.circle_stroke(pos, if is_sel { 8.5 } else { 7.0 }, Stroke::new(1.5, BG_DEEP));
            p.text(
                pos,
                Align2::CENTER_CENTER,
                format!("{}", idx + 1),
                FontId::proportional(9.5),
                BG_DEEP,
            );
        }

        p.text(
            Pos2::new(plot.right() - 4.0, plot.top() + 8.0),
            Align2::RIGHT_TOP,
            "Double-click to add band • Drag nodes • Scroll wheel adjusts Q",
            FontId::proportional(10.0),
            TEXT_MUTED,
        );
    });

    ui.add_space(8.0);

    // Band parameter editor table.
    card_frame().show(ui, |ui| {
        ui.label(
            RichText::new(format!("EQ BANDS ({})", eq.bands.len()))
                .size(12.0)
                .strong()
                .color(ACCENT_CYAN),
        );
        ui.add_space(4.0);

        let mut remove_idx: Option<usize> = None;

        egui::ScrollArea::vertical()
            .max_height(240.0)
            .show(ui, |ui| {
                for idx in 0..eq.bands.len() {
                    let id = eq.bands[idx].id;
                    let is_sel = state.selected_band == Some(id);
                    let row_bg = if is_sel {
                        Color32::from_rgba_unmultiplied(56, 189, 248, 22)
                    } else {
                        Color32::TRANSPARENT
                    };

                    egui::Frame::NONE
                        .fill(row_bg)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(6, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let band = &mut eq.bands[idx];
                                if ui.checkbox(&mut band.enabled, "").changed() {
                                    changed = true;
                                }
                                if ui
                                    .selectable_label(is_sel, format!("#{}", idx + 1))
                                    .clicked()
                                {
                                    state.selected_band = Some(id);
                                }

                                egui::ComboBox::from_id_salt(("eq_type", id))
                                    .width(108.0)
                                    .selected_text(band.filter_type.display_name())
                                    .show_ui(ui, |ui| {
                                        for ft in FilterType::ALL {
                                            if ui
                                                .selectable_value(
                                                    &mut band.filter_type,
                                                    ft,
                                                    ft.display_name(),
                                                )
                                                .changed()
                                            {
                                                state.selected_band = Some(id);
                                                changed = true;
                                            }
                                        }
                                    });

                                ui.label(RichText::new("Hz").size(11.0).color(TEXT_MUTED));
                                let freq_speed = (band.freq_hz * 0.01).max(0.5);
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut band.freq_hz)
                                            .range(15.0..=22_000.0)
                                            .speed(freq_speed)
                                            .fixed_decimals(1),
                                    )
                                    .changed()
                                {
                                    state.selected_band = Some(id);
                                    changed = true;
                                }

                                ui.label(RichText::new("dB").size(11.0).color(TEXT_MUTED));
                                if ui
                                    .add_enabled(
                                        band.filter_type.uses_gain(),
                                        egui::DragValue::new(&mut band.gain_db)
                                            .range(-24.0..=24.0)
                                            .speed(0.1)
                                            .fixed_decimals(1),
                                    )
                                    .changed()
                                {
                                    state.selected_band = Some(id);
                                    changed = true;
                                }

                                ui.label(RichText::new("Q").size(11.0).color(TEXT_MUTED));
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut band.q)
                                            .range(0.15..=24.0)
                                            .speed(0.03)
                                            .fixed_decimals(2),
                                    )
                                    .changed()
                                {
                                    state.selected_band = Some(id);
                                    changed = true;
                                }

                                egui::ComboBox::from_id_salt(("eq_ch", id))
                                    .width(86.0)
                                    .selected_text(band.channel_target.label())
                                    .show_ui(ui, |ui| {
                                        for target in [
                                            ChannelTarget::All,
                                            ChannelTarget::LeftOnly,
                                            ChannelTarget::RightOnly,
                                            ChannelTarget::CenterOnly,
                                            ChannelTarget::LfeOnly,
                                            ChannelTarget::SurroundsOnly,
                                        ] {
                                            if ui
                                                .selectable_value(
                                                    &mut band.channel_target,
                                                    target,
                                                    target.label(),
                                                )
                                                .changed()
                                            {
                                                changed = true;
                                            }
                                        }
                                    });

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .button(RichText::new("✕").color(ACCENT_ROSE))
                                            .on_hover_text("Delete band")
                                            .clicked()
                                        {
                                            remove_idx = Some(idx);
                                        }
                                    },
                                );
                            });
                        });
                }
            });

        if let Some(i) = remove_idx {
            let removed = eq.bands.remove(i);
            if state.selected_band == Some(removed.id) {
                state.selected_band = eq.bands.first().map(|b| b.id);
            }
            changed = true;
        }
    });

    // Silence unused import warning if indigo isn't directly referenced elsewhere.
    let _ = ACCENT_INDIGO;
    let _ = TEXT_PRIMARY;
    changed
}

fn freq_to_x(freq: f64, rect: Rect) -> f32 {
    let f = freq.clamp(MIN_FREQ, MAX_FREQ);
    let t = (f / MIN_FREQ).ln() / (MAX_FREQ / MIN_FREQ).ln();
    rect.left() + (t as f32) * rect.width()
}

fn x_to_freq(x: f32, rect: Rect) -> f64 {
    let t = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64;
    MIN_FREQ * (MAX_FREQ / MIN_FREQ).powf(t)
}

fn db_to_y(db: f64, rect: Rect) -> f32 {
    let d = db.clamp(MIN_DB, MAX_DB);
    let t = (d - MIN_DB) / (MAX_DB - MIN_DB);
    rect.bottom() - (t as f32) * rect.height()
}

fn y_to_db(y: f32, rect: Rect) -> f64 {
    let t = ((rect.bottom() - y) / rect.height()).clamp(0.0, 1.0) as f64;
    MIN_DB + t * (MAX_DB - MIN_DB)
}

fn band_pos(band: &EqBand, plot: Rect) -> Pos2 {
    let g = if band.filter_type.uses_gain() {
        band.gain_db
    } else {
        0.0
    };
    Pos2::new(freq_to_x(band.freq_hz, plot), db_to_y(g, plot))
}
