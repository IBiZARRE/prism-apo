use egui::{
    Align2, Color32, CornerRadius, FontId, Mesh, Pos2, Rect, RichText, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2,
};
use prism_core::eq_parser::{export_equalizer_apo, parse_equalizer_apo};
use prism_core::ipc::TelemetrySnapshot;
use prism_core::{ChannelTarget, EqBand, EqConfig, FilterType, SPECTRUM_BINS};
use prism_dsp::eq::{compute_auto_headroom_db, evaluate_eq_response_db};
use prism_dsp::Biquad;
use uuid::Uuid;

use crate::theme::{
    acrylic_card, lerp_color, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_MAGENTA,
    ACCENT_ROSE, ACCENT_VIOLET, BG_DEEP, BORDER_SUBTLE, GLASS_RECESSED, TEXT_MUTED, TEXT_PRIMARY,
};
use crate::widgets::{fluent_toggle, glass_chip_button, labeled_knob};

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

    // Ensure a band is selected whenever bands exist so the rotary channel strip is always ready.
    if state.selected_band.is_none()
        || !eq.bands.iter().any(|b| Some(b.id) == state.selected_band)
    {
        state.selected_band = eq.bands.first().map(|b| b.id);
    }

    // =========================================================================
    // Top Acrylic Controls Strip (Fluent Toggles, Preamp, Auto-Headroom, Actions)
    // =========================================================================
    acrylic_card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if fluent_toggle(ui, &mut eq.enabled, ACCENT_CYAN).changed() {
                changed = true;
            }
            ui.label(
                RichText::new("PARAMETRIC EQ ACTIVE")
                    .size(12.0)
                    .strong()
                    .color(if eq.enabled { TEXT_PRIMARY } else { TEXT_MUTED }),
            );

            ui.separator();

            ui.label(RichText::new("PREAMP:").size(11.0).strong().color(TEXT_MUTED));
            if ui
                .add(
                    egui::Slider::new(&mut eq.preamp_db, -24.0..=18.0)
                        .show_value(false)
                        .fixed_decimals(1),
                )
                .changed()
            {
                changed = true;
            }
            egui::Frame::NONE
                .fill(GLASS_RECESSED)
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(5))
                .inner_margin(egui::Margin::symmetric(7, 2))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("{:+.1} dB", eq.preamp_db))
                            .size(11.0)
                            .strong()
                            .color(ACCENT_AMBER),
                    );
                });

            ui.separator();

            if fluent_toggle(ui, &mut eq.auto_headroom, ACCENT_EMERALD)
                .on_hover_text(
                    "Automatically trims preamp by the maximum positive EQ peak so boosts never clip.",
                )
                .changed()
            {
                changed = true;
            }
            ui.label(RichText::new("AUTO-HEADROOM").size(11.0).strong().color(TEXT_PRIMARY));

            let auto_cut = if eq.auto_headroom {
                compute_auto_headroom_db(eq, sr)
            } else {
                0.0
            };
            let eff = eq.preamp_db + auto_cut;
            egui::Frame::NONE
                .fill(GLASS_RECESSED)
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(5))
                .inner_margin(egui::Margin::symmetric(7, 2))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("Effective: {eff:+.1} dB"))
                            .size(11.0)
                            .strong()
                            .color(if eff < -0.1 { ACCENT_EMERALD } else { TEXT_MUTED }),
                    );
                });
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button(RichText::new("+ ADD BAND").size(11.0).strong()).clicked() {
                let band = EqBand::new(FilterType::Peaking, 1000.0, 0.0, 1.41);
                state.selected_band = Some(band.id);
                eq.bands.push(band);
                changed = true;
            }
            if ui
                .button(RichText::new("IMPORT AUTOEQ (.TXT)").size(11.0).strong())
                .clicked()
            {
                if import_autoeq_dialog(eq, state) {
                    changed = true;
                }
            }
            if ui
                .button(RichText::new("EXPORT AUTOEQ (.TXT)").size(11.0).strong())
                .clicked()
            {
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
            if ui.button(RichText::new("FLATTEN ALL").size(11.0).strong()).clicked() {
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

    // =========================================================================
    // Centerpiece Smoked Acrylic EQ & Spectral 64-Band RTA Analyzer
    // =========================================================================
    acrylic_card(ui, |ui| {
        let canvas_h = 264.0;
        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), canvas_h),
            Sense::click_and_drag(),
        );
        let p = ui.painter_at(rect);

        p.rect_filled(rect, CornerRadius::same(8), GLASS_RECESSED);
        p.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0, BORDER_SUBTLE),
            StrokeKind::Inside,
        );

        let plot = rect.shrink2(Vec2::new(38.0, 22.0));
        let zero_y = db_to_y(0.0, plot);

        // Frequency grid lines (logarithmic scale).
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
                Stroke::new(0.8, Color32::from_rgba_unmultiplied(148, 176, 220, 28)),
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
                Stroke::new(1.1, Color32::from_rgba_unmultiplied(180, 204, 240, 82))
            } else {
                Stroke::new(0.8, Color32::from_rgba_unmultiplied(148, 176, 220, 24))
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

        // Live 64-band Spectral RTA Bars + Translucent Prism Ridge Envelope.
        let bar_slot = plot.width() / SPECTRUM_BINS as f32;
        let bar_w = (bar_slot - 2.0).max(2.0);
        let mut rta_pts: Vec<Pos2> = Vec::with_capacity(SPECTRUM_BINS);
        for i in 0..SPECTRUM_BINS {
            let frac = i as f32 / (SPECTRUM_BINS - 1) as f32;
            let cx = plot.left() + (i as f32 + 0.5) * bar_slot;
            let norm = ((telemetry.spectrum_db[i] + 84.0) / 84.0).clamp(0.0, 1.0);
            let y = plot.bottom() - norm * plot.height();
            rta_pts.push(Pos2::new(cx, y));

            if norm > 0.01 {
                let col = if frac < 0.45 {
                    lerp_color(ACCENT_CYAN, ACCENT_VIOLET, frac / 0.45)
                } else {
                    lerp_color(ACCENT_VIOLET, ACCENT_CYAN, (frac - 0.45) / 0.55)
                };
                let bar_rect = Rect::from_min_max(
                    Pos2::new(cx - bar_w * 0.5, y),
                    Pos2::new(cx + bar_w * 0.5, plot.bottom()),
                );
                p.rect_filled(
                    bar_rect,
                    CornerRadius::same(1),
                    Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 64),
                );
                // Bright top cap LED pixel on each RTA bar.
                let cap_rect = Rect::from_min_size(
                    Pos2::new(cx - bar_w * 0.5, y),
                    Vec2::new(bar_w, 2.0),
                );
                p.rect_filled(
                    cap_rect,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 150),
                );
            }
        }
        if rta_pts.len() >= 2 {
            // Smooth violet-magenta translucent ridge trace above the RTA bars.
            p.add(Shape::line(
                rta_pts,
                Stroke::new(1.3, Color32::from_rgba_unmultiplied(192, 132, 252, 135)),
            ));
        }

        // Combined EQ response spline points.
        let steps = 200usize;
        let mut curve_pts = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = i as f64 / steps as f64;
            let freq = MIN_FREQ * (MAX_FREQ / MIN_FREQ).powf(t);
            let db = evaluate_eq_response_db(eq, freq, sr).clamp(MIN_DB, MAX_DB);
            curve_pts.push(Pos2::new(freq_to_x(freq, plot), db_to_y(db, plot)));
        }

        // Translucent optical prism fill between 0 dB line and the EQ curve (using egui::Mesh).
        if eq.enabled && curve_pts.len() >= 2 {
            let mut mesh = Mesh::default();
            for i in 0..curve_pts.len() - 1 {
                let p0 = curve_pts[i];
                let p1 = curve_pts[i + 1];
                let t0 = i as f32 / (curve_pts.len() - 1) as f32;
                let t1 = (i + 1) as f32 / (curve_pts.len() - 1) as f32;
                let c0 = lerp_color(ACCENT_VIOLET, ACCENT_CYAN, t0);
                let c1 = lerp_color(ACCENT_VIOLET, ACCENT_CYAN, t1);
                let fill0 = Color32::from_rgba_unmultiplied(c0.r(), c0.g(), c0.b(), 54);
                let fill1 = Color32::from_rgba_unmultiplied(c1.r(), c1.g(), c1.b(), 54);
                let base0 = Color32::from_rgba_unmultiplied(c0.r(), c0.g(), c0.b(), 8);
                let base1 = Color32::from_rgba_unmultiplied(c1.r(), c1.g(), c1.b(), 8);

                let idx = mesh.vertices.len() as u32;
                mesh.colored_vertex(p0, fill0);
                mesh.colored_vertex(p1, fill1);
                mesh.colored_vertex(Pos2::new(p1.x, zero_y), base1);
                mesh.colored_vertex(Pos2::new(p0.x, zero_y), base0);
                mesh.add_triangle(idx, idx + 1, idx + 2);
                mesh.add_triangle(idx, idx + 2, idx + 3);
            }
            p.add(Shape::mesh(mesh));
        }

        // Individual warm amber curve for selected band.
        if let Some(sel_id) = state.selected_band {
            if let Some(band) = eq.bands.iter().find(|b| b.id == sel_id && b.enabled) {
                let bq = Biquad::design(band.filter_type, sr, band.freq_hz, band.gain_db, band.q);
                let mut band_pts = Vec::with_capacity(141);
                for i in 0..=140 {
                    let t = i as f64 / 140.0;
                    let freq = MIN_FREQ * (MAX_FREQ / MIN_FREQ).powf(t);
                    let db = bq.magnitude_db(freq, sr).clamp(MIN_DB, MAX_DB);
                    band_pts.push(Pos2::new(freq_to_x(freq, plot), db_to_y(db, plot)));
                }
                p.add(Shape::line(
                    band_pts,
                    Stroke::new(1.5, Color32::from_rgba_unmultiplied(251, 191, 36, 175)),
                ));
            }
        }

        // Glowing combined EQ spline (soft prism bloom + crisp cyan-to-violet core).
        if eq.enabled {
            for i in 0..curve_pts.len().saturating_sub(1) {
                let t = i as f32 / (curve_pts.len() - 1) as f32;
                let col = lerp_color(ACCENT_CYAN, ACCENT_VIOLET, (t * 0.7).min(1.0));
                let seg = [curve_pts[i], curve_pts[i + 1]];
                p.line_segment(
                    seg,
                    Stroke::new(6.0, Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 36)),
                );
                p.line_segment(seg, Stroke::new(2.3, col));
            }
        } else {
            p.add(Shape::line(curve_pts, Stroke::new(1.8, TEXT_MUTED)));
        }

        // Pointer interaction with EQ nodes (click, drag, double-click add, scroll Q).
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

        if response.clicked() || response.drag_started() {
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
                    if response.drag_started() {
                        state.dragging_band = Some(id);
                    }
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

        // Draw glowing numbered EQ control nodes + floating callout pill on selected node.
        for (idx, band) in eq.bands.iter().enumerate() {
            let pos = band_pos(band, plot);
            let is_sel = state.selected_band == Some(band.id);
            let node_col = if !band.enabled {
                Color32::from_rgb(80, 90, 108)
            } else if is_sel {
                ACCENT_AMBER
            } else {
                ACCENT_CYAN
            };

            // Outer soft halo glow.
            p.circle_filled(
                pos,
                if is_sel { 15.0 } else { 11.0 },
                Color32::from_rgba_unmultiplied(
                    node_col.r(),
                    node_col.g(),
                    node_col.b(),
                    if is_sel { 64 } else { 32 },
                ),
            );
            p.circle_filled(pos, if is_sel { 9.5 } else { 8.0 }, BG_DEEP);
            p.circle_stroke(pos, if is_sel { 9.5 } else { 8.0 }, Stroke::new(2.0, node_col));
            p.text(
                pos,
                Align2::CENTER_CENTER,
                format!("{}", idx + 1),
                FontId::proportional(9.5),
                node_col,
            );

            // Crisp floating callout pill above the selected node.
            if is_sel {
                let badge = if band.filter_type.uses_gain() {
                    format!("{}  {:+.1} dB", format_freq_short(band.freq_hz), band.gain_db)
                } else {
                    format!("{}  Q {:.2}", format_freq_short(band.freq_hz), band.q)
                };
                let galley = p.layout_no_wrap(badge, FontId::proportional(10.5), ACCENT_AMBER);
                let pill_size = galley.size() + Vec2::new(14.0, 6.0);
                let above_y = (pos.y - 24.0).max(plot.top() + pill_size.y * 0.5 + 2.0);
                let pill_x = pos
                    .x
                    .clamp(plot.left() + pill_size.x * 0.5 + 4.0, plot.right() - pill_size.x * 0.5 - 4.0);
                let pill_rect = Rect::from_center_size(Pos2::new(pill_x, above_y), pill_size);
                p.rect_filled(
                    pill_rect,
                    CornerRadius::same(5),
                    Color32::from_rgba_unmultiplied(14, 19, 32, 232),
                );
                p.rect_stroke(
                    pill_rect,
                    CornerRadius::same(5),
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(251, 191, 36, 155)),
                    StrokeKind::Inside,
                );
                p.galley(
                    Pos2::new(
                        pill_rect.center().x - galley.size().x * 0.5,
                        pill_rect.center().y - galley.size().y * 0.5,
                    ),
                    galley,
                    ACCENT_AMBER,
                );
            }
        }

        p.text(
            Pos2::new(plot.right() - 4.0, plot.top() + 6.0),
            Align2::RIGHT_TOP,
            "Double-click to add band • Drag nodes • Scroll wheel adjusts Q",
            FontId::proportional(10.0),
            TEXT_MUTED,
        );
    });

    ui.add_space(8.0);

    // =========================================================================
    // Bottom Split Section: Left Rotary Channel Strip | Right Compact Band Table
    // =========================================================================
    let total_w = ui.available_width();
    let left_w = (total_w * 0.37).clamp(320.0, 395.0);
    let right_w = (total_w - left_w - 10.0).max(340.0);

    ui.horizontal_top(|ui| {
        // Bottom-Left: Hardware-Glass Rotary Channel Strip for Selected Band.
        ui.allocate_ui_with_layout(
            Vec2::new(left_w, 248.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                acrylic_card(ui, |ui| {
                    ui.set_min_height(224.0);
                    // Band selector chip strip (#1 .. #N).
                    ui.horizontal_wrapped(|ui| {
                        for (idx, band) in eq.bands.iter().enumerate() {
                            let is_sel = state.selected_band == Some(band.id);
                            let dot = if !band.enabled {
                                Color32::from_rgb(80, 90, 108)
                            } else if is_sel {
                                ACCENT_AMBER
                            } else if idx < 4 {
                                Color32::from_rgb(245, 180, 70)
                            } else {
                                ACCENT_CYAN
                            };
                            if glass_chip_button(ui, &format!("#{}", idx + 1), is_sel, Some(dot))
                                .clicked()
                            {
                                state.selected_band = Some(band.id);
                            }
                        }
                    });

                    ui.add_space(10.0);

                    if let Some(sel_id) = state.selected_band {
                        if let Some(band) = eq.bands.iter_mut().find(|b| b.id == sel_id) {
                            // 4 Machined Glowing Rotary Dials: FREQUENCY, GAIN, Q FACTOR, PREAMP.
                            ui.columns(4, |cols| {
                                if labeled_knob(
                                    &mut cols[0],
                                    ("eq_knob_freq", sel_id),
                                    "FREQUENCY",
                                    format_freq_short(band.freq_hz),
                                    &mut band.freq_hz,
                                    15.0..=22_000.0,
                                    1000.0,
                                    true,
                                    ACCENT_CYAN,
                                    ACCENT_VIOLET,
                                ) {
                                    changed = true;
                                }
                                if labeled_knob(
                                    &mut cols[1],
                                    ("eq_knob_gain", sel_id),
                                    "GAIN",
                                    format!("{:+.1} dB", band.gain_db),
                                    &mut band.gain_db,
                                    -24.0..=24.0,
                                    0.0,
                                    false,
                                    ACCENT_CYAN,
                                    ACCENT_MAGENTA,
                                ) {
                                    changed = true;
                                }
                                if labeled_knob(
                                    &mut cols[2],
                                    ("eq_knob_q", sel_id),
                                    "Q FACTOR",
                                    format!("{:.2}", band.q),
                                    &mut band.q,
                                    0.15..=24.0,
                                    1.0,
                                    true,
                                    ACCENT_AMBER,
                                    Color32::from_rgb(253, 224, 71),
                                ) {
                                    changed = true;
                                }
                                if labeled_knob(
                                    &mut cols[3],
                                    "eq_knob_preamp",
                                    "PREAMP",
                                    format!("{:+.1} dB", eq.preamp_db),
                                    &mut eq.preamp_db,
                                    -24.0..=18.0,
                                    0.0,
                                    false,
                                    ACCENT_AMBER,
                                    ACCENT_CYAN,
                                ) {
                                    changed = true;
                                }
                            });

                            ui.add_space(10.0);

                            // Bottom row of channel strip: Filter Type + Channel Target.
                            ui.horizontal(|ui| {
                                egui::ComboBox::from_id_salt(("strip_filter_type", sel_id))
                                    .width(125.0)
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
                                                changed = true;
                                            }
                                        }
                                    });

                                egui::ComboBox::from_id_salt(("strip_ch_target", sel_id))
                                    .width(90.0)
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
                            });
                        }
                    } else {
                        ui.label(
                            RichText::new("Double-click the graph or click '+ ADD BAND' to add a band.")
                                .color(TEXT_MUTED),
                        );
                    }
                });
            },
        );

        ui.add_space(2.0);

        // Bottom-Right: Compact Scrollable Frosted Band Table.
        ui.allocate_ui_with_layout(
            Vec2::new(right_w, 248.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                acrylic_card(ui, |ui| {
                    ui.set_min_height(224.0);
                    let mut remove_idx: Option<usize> = None;

                    egui::ScrollArea::vertical()
                        .id_salt("eq_band_table_scroll")
                        .max_height(224.0)
                        .show(ui, |ui| {
                            for idx in 0..eq.bands.len() {
                                let id = eq.bands[idx].id;
                                let is_sel = state.selected_band == Some(id);
                                let row_bg = if is_sel {
                                    Color32::from_rgba_unmultiplied(56, 189, 248, 32)
                                } else {
                                    Color32::TRANSPARENT
                                };
                                let row_stroke = if is_sel {
                                    Stroke::new(
                                        1.0,
                                        Color32::from_rgba_unmultiplied(56, 204, 255, 95),
                                    )
                                } else {
                                    Stroke::NONE
                                };

                                egui::Frame::NONE
                                    .fill(row_bg)
                                    .stroke(row_stroke)
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(egui::Margin::symmetric(6, 3))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            let band = &mut eq.bands[idx];
                                            if ui.checkbox(&mut band.enabled, "").changed() {
                                                changed = true;
                                            }
                                            if ui
                                                .selectable_label(
                                                    is_sel,
                                                    RichText::new(format!("#{}", idx + 1))
                                                        .strong()
                                                        .color(if is_sel {
                                                            ACCENT_CYAN
                                                        } else {
                                                            TEXT_PRIMARY
                                                        }),
                                                )
                                                .clicked()
                                            {
                                                state.selected_band = Some(id);
                                            }

                                            egui::ComboBox::from_id_salt(("eq_type", id))
                                                .width(102.0)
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

                                            ui.label(RichText::new("Hz").size(10.5).color(TEXT_MUTED));
                                            let freq_speed = (band.freq_hz * 0.01).max(0.5);
                                            if ui
                                                .add(
                                                    egui::DragValue::new(&mut band.freq_hz)
                                                        .range(15.0..=22_000.0)
                                                        .speed(freq_speed)
                                                        .fixed_decimals(0),
                                                )
                                                .changed()
                                            {
                                                state.selected_band = Some(id);
                                                changed = true;
                                            }

                                            ui.label(RichText::new("dB").size(10.5).color(TEXT_MUTED));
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

                                            ui.label(RichText::new("Q").size(10.5).color(TEXT_MUTED));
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

                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui
                                                        .button(
                                                            RichText::new("✕").color(ACCENT_ROSE),
                                                        )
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
            },
        );
    });

    changed
}

fn import_autoeq_dialog(eq: &mut EqConfig, state: &mut EqViewState) -> bool {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Equalizer APO / AutoEQ", &["txt"])
        .pick_file()
    else {
        return false;
    };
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
                true
            } else {
                state.last_message = Some("No supported EQ filters found in selected file.".into());
                false
            }
        }
        Err(e) => {
            state.last_message = Some(format!("Failed to read file: {e}"));
            false
        }
    }
}

fn format_freq_short(hz: f64) -> String {
    if hz >= 10_000.0 {
        format!("{:.1} kHz", hz / 1000.0)
    } else if hz >= 1_000.0 {
        format!("{:.2} kHz", hz / 1000.0)
    } else {
        format!("{:.0} Hz", hz)
    }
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
