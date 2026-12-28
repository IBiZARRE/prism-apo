use std::path::PathBuf;

use egui::{Color32, CornerRadius, Pos2, RichText, Sense, Shape, Stroke, StrokeKind, Ui};
use prism_core::wav_loader::load_wav_ir;
use prism_core::{ConvolverConfig, PrismPaths};

use crate::theme::{
    acrylic_card, status_pill, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_ROSE,
    ACCENT_VIOLET, BORDER_SUBTLE, GLASS_RECESSED, TEXT_MUTED, TEXT_PRIMARY,
};
use crate::widgets::{fluent_toggle, labeled_knob};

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

    acrylic_card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if fluent_toggle(ui, &mut conv.enabled, ACCENT_CYAN).changed() {
                changed = true;
            }
            ui.label(
                RichText::new("PARTITIONED FFT CONVOLVER ACTIVE")
                    .strong()
                    .size(13.0)
                    .color(if conv.enabled { TEXT_PRIMARY } else { TEXT_MUTED }),
            );
            if !state.mode_badge.is_empty() {
                status_pill(ui, &state.mode_badge, ACCENT_EMERALD);
            }
        });
        ui.add_space(5.0);
        ui.label(
            RichText::new(
                "Load REW room correction sweeps, headphone/speaker filters, 4-channel True Stereo reverbs, or 14-channel HeSuVi 7.1 HRIR files (.wav). Imported files are automatically staged into ProgramData so Windows audiodg.exe always has read access.",
            )
            .size(12.0)
            .color(TEXT_MUTED),
        );
        ui.add_space(10.0);

        ui.horizontal_wrapped(|ui| {
            if ui
                .button(RichText::new("IMPORT IMPULSE RESPONSE (.WAV)").size(11.5).strong())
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

            if conv.ir_path.is_some()
                && ui
                    .button(RichText::new("UNLOAD IR").size(11.5).color(ACCENT_ROSE))
                    .clicked()
            {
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

    // Smoked glass waveform viewer.
    acrylic_card(ui, |ui| {
        ui.label(
            RichText::new("IMPULSE RESPONSE WAVEFORM")
                .size(11.5)
                .strong()
                .color(ACCENT_CYAN),
        );
        ui.add_space(6.0);
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 170.0), Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, CornerRadius::same(8), GLASS_RECESSED);
        p.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0, BORDER_SUBTLE),
            StrokeKind::Inside,
        );
        let mid_y = rect.center().y;
        p.line_segment(
            [Pos2::new(rect.left() + 8.0, mid_y), Pos2::new(rect.right() - 8.0, mid_y)],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(148, 176, 220, 48)),
        );

        if state.waveform_preview.len() >= 2 {
            let plot = rect.shrink2(egui::vec2(10.0, 14.0));
            let n = state.waveform_preview.len();
            let mut pts = Vec::with_capacity(n);
            for (i, &val) in state.waveform_preview.iter().enumerate() {
                let x = plot.left() + (i as f32 / (n - 1) as f32) * plot.width();
                let y = mid_y - val * (plot.height() * 0.48);
                pts.push(Pos2::new(x, y));
            }
            p.add(Shape::line(
                pts.clone(),
                Stroke::new(4.5, Color32::from_rgba_unmultiplied(56, 204, 255, 42)),
            ));
            p.add(Shape::line(pts, Stroke::new(1.9, ACCENT_CYAN)));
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

    // Rotary controls + Partition settings.
    acrylic_card(ui, |ui| {
        ui.label(
            RichText::new("CONVOLVER ENGINE SETTINGS")
                .size(11.5)
                .strong()
                .color(ACCENT_CYAN),
        );
        ui.add_space(10.0);

        ui.columns(2, |cols| {
            cols[0].columns(2, |knobs| {
                let mut wet_pct = conv.wet_mix * 100.0;
                if labeled_knob(
                    &mut knobs[0],
                    "conv_wet_knob",
                    "WET / DRY",
                    format!("{wet_pct:.0}%"),
                    &mut wet_pct,
                    0.0..=100.0,
                    100.0,
                    false,
                    ACCENT_CYAN,
                    ACCENT_VIOLET,
                ) {
                    conv.wet_mix = wet_pct / 100.0;
                    changed = true;
                }
                if labeled_knob(
                    &mut knobs[1],
                    "conv_preamp_knob",
                    "PREAMP",
                    format!("{:+.1} dB", conv.preamp_db),
                    &mut conv.preamp_db,
                    -24.0..=18.0,
                    0.0,
                    false,
                    ACCENT_AMBER,
                    ACCENT_CYAN,
                ) {
                    changed = true;
                }
            });

            cols[1].vertical(|ui| {
                ui.label(RichText::new("FFT Partition Block Size:").size(11.5).color(TEXT_MUTED));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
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
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if fluent_toggle(ui, &mut conv.auto_normalize, ACCENT_EMERALD).changed() {
                        changed = true;
                    }
                    ui.label("Auto-normalize IR L2 energy (prevents gain jumps)");
                });
            });
        });
    });

    changed
}
