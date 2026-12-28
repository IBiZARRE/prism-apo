use std::path::PathBuf;

use egui::{Color32, CornerRadius, Pos2, RichText, Sense, Shape, Stroke, StrokeKind, Ui};
use prism_core::wav_loader::load_wav_ir;
use prism_core::{ConvolverConfig, PrismPaths};

use crate::theme::{
    card_frame, status_pill, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_ROSE, BG_DEEP,
    BORDER_SUBTLE, TEXT_MUTED,
};

#[derive(Default)]
pub struct ConvolverViewState {
    cached_path: Option<PathBuf>,
    waveform_preview: Vec<f32>,
    meta_summary: String,
    mode_badge: String,
    status_msg: Option<String>,
}

impl ConvolverViewState {
    fn refresh_preview(&mut self, path: &Option<PathBuf>) {
        if &self.cached_path == path {
            return;
        }
        self.cached_path = path.clone();
        self.waveform_preview.clear();
        self.meta_summary.clear();
        self.mode_badge.clear();

        let Some(p) = path else {
            return;
        };
        match load_wav_ir(p) {
            Ok(ir) => {
                let ch = ir.num_channels();
                let frames = ir.num_frames();
                let dur_ms = (frames as f64 / f64::from(ir.sample_rate.max(1))) * 1000.0;
                self.meta_summary = format!(
                    "{ch} ch • {} Hz • {frames} samples ({dur_ms:.1} ms)",
                    ir.sample_rate
                );
                self.mode_badge = match ch {
                    1 => "Mono IR".into(),
                    2 => "Stereo IR".into(),
                    4 => "4-ch True Stereo Matrix".into(),
                    14 => "14-ch HeSuVi 7.1 Binaural HRIR".into(),
                    6 | 8 => format!("{ch}-ch Multichannel Room IR"),
                    _ => format!("{ch}-ch Impulse Response"),
                };

                // Downsample channel 0 into 220 display bins for crisp waveform rendering.
                if let Some(ch0) = ir.channels.first() {
                    let bins = 220usize;
                    let max_amp = ch0.iter().map(|v| v.abs()).fold(1e-9_f64, f64::max);
                    let stride = (ch0.len() as f64 / bins as f64).max(1.0);
                    for b in 0..bins {
                        let start = (b as f64 * stride) as usize;
                        let end = (((b + 1) as f64 * stride) as usize).min(ch0.len());
                        let peak = ch0[start..end.max(start + 1).min(ch0.len())]
                            .iter()
                            .copied()
                            .fold(0.0_f64, |acc, v| if v.abs() > acc.abs() { v } else { acc });
                        self.waveform_preview.push((peak / max_amp) as f32);
                    }
                }
            }
            Err(e) => {
                self.meta_summary = format!("Error loading WAV: {e}");
                self.mode_badge = "Load Error".into();
            }
        }
    }
}

pub fn show_convolver_view(
    ui: &mut Ui,
    conv: &mut ConvolverConfig,
    paths: &PrismPaths,
    state: &mut ConvolverViewState,
) -> bool {
    let mut changed = false;
    state.refresh_preview(&conv.ir_path);

    card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(
                    &mut conv.enabled,
                    RichText::new("Partitioned FFT Convolver Active").strong().size(14.0),
                )
                .changed()
            {
                changed = true;
            }
            if !state.mode_badge.is_empty() {
                status_pill(ui, &state.mode_badge, ACCENT_EMERALD);
            }
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Load REW room correction sweeps, audiophile speaker/headphone filters, 4-channel True Stereo reverbs, or 14-channel HeSuVi 7.1 HRIR files (.wav). Imported files are automatically staged into ProgramData so Windows audiodg.exe can read them reliably.",
            )
            .size(12.0)
            .color(TEXT_MUTED),
        );
        ui.add_space(10.0);

        ui.horizontal_wrapped(|ui| {
            if ui
                .button(RichText::new("Import Impulse Response (.wav)").strong())
                .clicked()
            {
                if let Some(src) = rfd::FileDialog::new()
                    .add_filter("WAV Impulse Response", &["wav"])
                    .pick_file()
                {
                    match paths.stage_ir_file(&src) {
                        Ok(staged) => {
                            let name = src
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "Impulse.wav".into());
                            conv.ir_path = Some(staged);
                            conv.ir_display_name = name.clone();
                            conv.enabled = true;
                            state.status_msg = Some(format!("Loaded & staged `{name}` for APO."));
                            state.cached_path = None;
                            changed = true;
                        }
                        Err(e) => {
                            state.status_msg = Some(format!("Failed to stage IR file: {e}"));
                        }
                    }
                }
            }

            if conv.ir_path.is_some() && ui.button(RichText::new("Unload IR").color(ACCENT_ROSE)).clicked() {
                conv.ir_path = None;
                conv.ir_display_name = "None loaded".into();
                conv.enabled = false;
                state.status_msg = Some("Impulse response unloaded.".into());
                changed = true;
            }

            ui.label(RichText::new(format!("Active IR: {}", conv.ir_display_name)).strong());
        });

        if !state.meta_summary.is_empty() {
            ui.add_space(4.0);
            ui.label(RichText::new(&state.meta_summary).size(11.5).color(ACCENT_CYAN));
        }
        if let Some(ref msg) = state.status_msg {
            ui.label(RichText::new(msg).size(11.5).color(ACCENT_AMBER));
        }
    });

    ui.add_space(10.0);

    // Waveform preview card.
    card_frame().show(ui, |ui| {
        ui.label(RichText::new("IMPULSE RESPONSE WAVEFORM").size(12.0).strong().color(ACCENT_CYAN));
        ui.add_space(6.0);
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 150.0), Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, CornerRadius::same(8), BG_DEEP);
        p.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0, BORDER_SUBTLE),
            StrokeKind::Inside,
        );
        let mid_y = rect.center().y;
        p.line_segment(
            [Pos2::new(rect.left() + 8.0, mid_y), Pos2::new(rect.right() - 8.0, mid_y)],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(148, 163, 184, 50)),
        );

        if state.waveform_preview.len() >= 2 {
            let plot = rect.shrink2(egui::vec2(10.0, 12.0));
            let n = state.waveform_preview.len();
            let mut pts = Vec::with_capacity(n);
            for (i, &val) in state.waveform_preview.iter().enumerate() {
                let x = plot.left() + (i as f32 / (n - 1) as f32) * plot.width();
                let y = mid_y - val * (plot.height() * 0.48);
                pts.push(Pos2::new(x, y));
            }
            p.add(Shape::line(pts, Stroke::new(1.8, ACCENT_CYAN)));
        } else {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Import a .wav Impulse Response to preview its time-domain signature",
                egui::FontId::proportional(12.5),
                TEXT_MUTED,
            );
        }
    });

    ui.add_space(10.0);

    // Convolver parameters card.
    card_frame().show(ui, |ui| {
        ui.label(RichText::new("CONVOLVER ENGINE SETTINGS").size(12.0).strong().color(ACCENT_CYAN));
        ui.add_space(8.0);

        egui::Grid::new("convolver_params_grid")
            .num_columns(2)
            .spacing([18.0, 10.0])
            .show(ui, |ui| {
                ui.label("Wet / Dry Mix:");
                let mut wet_pct = conv.wet_mix * 100.0;
                if ui
                    .add(
                        egui::Slider::new(&mut wet_pct, 0.0..=100.0)
                            .suffix("%")
                            .fixed_decimals(0),
                    )
                    .changed()
                {
                    conv.wet_mix = wet_pct / 100.0;
                    changed = true;
                }
                ui.end_row();

                ui.label("Convolver Preamp:");
                if ui
                    .add(
                        egui::Slider::new(&mut conv.preamp_db, -24.0..=18.0)
                            .suffix(" dB")
                            .fixed_decimals(1),
                    )
                    .changed()
                {
                    changed = true;
                }
                ui.end_row();

                ui.label("FFT Partition Block Size:");
                ui.horizontal(|ui| {
                    for &blk in &[256usize, 512, 1024, 2048] {
                        if ui
                            .selectable_value(
                                &mut conv.partition_size,
                                blk,
                                format!("{blk} samples"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    }
                });
                ui.end_row();

                ui.label("Energy Normalization:");
                if ui
                    .checkbox(
                        &mut conv.auto_normalize,
                        "Auto-normalize IR L2 energy (prevents unexpected gain jumps)",
                    )
                    .changed()
                {
                    changed = true;
                }
                ui.end_row();
            });
    });

    changed
}
