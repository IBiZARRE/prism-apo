//! Custom Acrylic Prism & Pro-Console studio widgets:
//! - Optical prism vector logo
//! - Machined glowing rotary knobs with LED arc rings
//! - Fluent 2 animated pill toggle switches
//! - Prism gradient-underlined studio tabs
//! - Segmented LED Peak / Gain-Reduction studio meters
//! - Atmospheric smoked sapphire-violet aurora backdrop

use std::f32::consts::PI;
use std::ops::RangeInclusive;

use egui::{
    Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, Response, RichText, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2,
};

use crate::theme::{
    lerp_color, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_MAGENTA, ACCENT_ROSE,
    ACCENT_VIOLET, BG_DEEP, BORDER_SUBTLE, GLASS_CHIP, GLASS_RECESSED, GLASS_WINDOW_TINT,
    SPECULAR_TOP, TEXT_MUTED, TEXT_PRIMARY,
};

/// Paint the smoked sapphire-cyan-violet atmospheric glass backdrop behind the entire window.
/// When Windows 11 OS DWM Acrylic/Mica is active (`has_os_backdrop == true`), only a light
/// translucent smoked tint + delicate optical corner sheen is painted so the real live
/// desktop blur shines directly through.
pub fn paint_prism_backdrop(painter: &egui::Painter, rect: Rect, has_os_backdrop: bool) {
    if has_os_backdrop {
        painter.rect_filled(rect, CornerRadius::ZERO, GLASS_WINDOW_TINT);
        // Ultra-subtle optical prism refraction mist near top-left & bottom-right corners.
        painter.circle_filled(
            Pos2::new(rect.left() + rect.width() * 0.14, rect.top() + rect.height() * 0.12),
            rect.width() * 0.28,
            Color32::from_rgba_unmultiplied(56, 204, 255, 11),
        );
        painter.circle_filled(
            Pos2::new(rect.right() - rect.width() * 0.16, rect.bottom() - rect.height() * 0.18),
            rect.width() * 0.30,
            Color32::from_rgba_unmultiplied(168, 85, 247, 12),
        );
    } else {
        // Rich smoked obsidian + soft blurred sapphire/cyan/violet frosted glass clouds.
        painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_rgb(11, 15, 25));

        let glows: [(f32, f32, f32, Color32); 5] = [
            (0.14, 0.22, 0.36, Color32::from_rgba_unmultiplied(32, 124, 210, 26)),
            (0.46, 0.48, 0.42, Color32::from_rgba_unmultiplied(118, 62, 198, 22)),
            (0.84, 0.26, 0.34, Color32::from_rgba_unmultiplied(40, 178, 226, 20)),
            (0.28, 0.82, 0.34, Color32::from_rgba_unmultiplied(156, 72, 228, 22)),
            (0.76, 0.84, 0.32, Color32::from_rgba_unmultiplied(36, 130, 210, 18)),
        ];
        for (fx, fy, rad_frac, col) in glows {
            let center = Pos2::new(rect.left() + rect.width() * fx, rect.top() + rect.height() * fy);
            let r = rect.width().max(rect.height()) * rad_frac;
            // Multi-shell radial falloff for silky Gaussian-like background blur.
            for (scale, alpha_mult) in [(1.0_f32, 0.30_f32), (0.68, 0.50), (0.40, 0.70)] {
                let c = Color32::from_rgba_unmultiplied(
                    col.r(),
                    col.g(),
                    col.b(),
                    ((col.a() as f32) * alpha_mult) as u8,
                );
                painter.circle_filled(center, r * scale, c);
            }
        }
    }
}

/// Draw the optical PrismAPO triangle logo with incoming beam and spectral dispersion.
pub fn draw_prism_logo(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();

    let apex = Pos2::new(rect.center().x - size * 0.03, rect.top() + size * 0.10);
    let bl = Pos2::new(rect.left() + size * 0.14, rect.bottom() - size * 0.12);
    let br = Pos2::new(rect.right() - size * 0.18, rect.bottom() - size * 0.12);

    // Incoming white beam from bottom-left into the prism face.
    let entry = Pos2::new(
        (apex.x + bl.x) * 0.52,
        (apex.y + bl.y) * 0.56,
    );
    p.line_segment(
        [Pos2::new(rect.left() + 1.0, entry.y + size * 0.10), entry],
        Stroke::new(2.0, Color32::from_rgba_unmultiplied(235, 245, 255, 220)),
    );

    // Refracted spectral fan exiting the right prism face.
    let exit_top = Pos2::new((apex.x + br.x) * 0.52, (apex.y + br.y) * 0.46);
    let exit_bot = Pos2::new((apex.x + br.x) * 0.58, (apex.y + br.y) * 0.62);
    let rays = [
        (exit_top, Pos2::new(rect.right() - 1.0, exit_top.y - size * 0.04), ACCENT_CYAN),
        (
            Pos2::new((exit_top.x + exit_bot.x) * 0.5, (exit_top.y + exit_bot.y) * 0.5),
            Pos2::new(rect.right() - 1.0, exit_top.y + size * 0.08),
            ACCENT_VIOLET,
        ),
        (exit_bot, Pos2::new(rect.right() - 1.0, exit_bot.y + size * 0.14), ACCENT_MAGENTA),
    ];
    for (a, b, col) in rays {
        p.line_segment([a, b], Stroke::new(2.2, col));
    }

    // Translucent glass prism body + internal specular facet.
    p.add(Shape::convex_polygon(
        vec![apex, br, bl],
        Color32::from_rgba_unmultiplied(30, 44, 72, 200),
        Stroke::new(1.6, Color32::from_rgba_unmultiplied(186, 230, 253, 225)),
    ));
    p.line_segment(
        [entry, exit_top],
        Stroke::new(1.2, Color32::from_rgba_unmultiplied(255, 255, 255, 110)),
    );
}

/// Windows 11 Fluent 2 animated pill toggle switch.
pub fn fluent_toggle(ui: &mut Ui, on: &mut bool, accent: Color32) -> Response {
    let desired = Vec2::new(36.0, 19.0);
    let (rect, mut response) = ui.allocate_exact_size(desired, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }

    let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
    let p = ui.painter();
    let radius = rect.height() * 0.5;

    let off_fill = Color32::from_rgba_unmultiplied(32, 42, 62, 210);
    let on_fill = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 195);
    let track_fill = lerp_color(off_fill, on_fill, how_on);
    let border_col = lerp_color(BORDER_SUBTLE, accent, how_on);

    if how_on > 0.1 {
        p.rect_filled(
            rect.expand(1.5),
            CornerRadius::same((radius + 1.5) as u8),
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), (how_on * 42.0) as u8),
        );
    }

    p.rect_filled(rect, CornerRadius::same(radius as u8), track_fill);
    p.rect_stroke(
        rect,
        CornerRadius::same(radius as u8),
        Stroke::new(1.0, border_col),
        StrokeKind::Inside,
    );

    let thumb_r = radius - 3.2;
    let x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
    let thumb_center = Pos2::new(x, rect.center().y);
    p.circle_filled(
        thumb_center,
        thumb_r,
        lerp_color(Color32::from_rgb(185, 198, 218), Color32::WHITE, how_on),
    );

    response
}

/// Studio tab button with a glowing cyan-to-violet optical prism bottom indicator when active.
pub fn prism_tab_button(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let font = FontId::proportional(13.0);
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        font,
        if selected { Color32::WHITE } else { TEXT_MUTED },
    );
    let pad = Vec2::new(14.0, 7.0);
    let desired = galley.size() + pad * 2.0;
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    let p = ui.painter();

    let bg = if selected {
        Color32::from_rgba_unmultiplied(32, 46, 72, 200)
    } else if response.hovered() {
        Color32::from_rgba_unmultiplied(30, 40, 62, 145)
    } else {
        Color32::from_rgba_unmultiplied(20, 27, 42, 110)
    };

    let border = if selected {
        Color32::from_rgba_unmultiplied(120, 180, 240, 95)
    } else if response.hovered() {
        BORDER_SUBTLE
    } else {
        Color32::from_rgba_unmultiplied(148, 176, 220, 26)
    };

    p.rect_filled(rect, CornerRadius::same(7), bg);
    p.rect_stroke(rect, CornerRadius::same(7), Stroke::new(1.0, border), StrokeKind::Inside);

    if selected {
        // Luminous cyan -> violet prism gradient underline bar.
        let segs = 16usize;
        let y = rect.bottom() - 2.0;
        let x0 = rect.left() + 8.0;
        let x1 = rect.right() - 8.0;
        let step = (x1 - x0) / segs as f32;
        for i in 0..segs {
            let t = i as f32 / (segs - 1) as f32;
            let col = lerp_color(ACCENT_CYAN, ACCENT_VIOLET, t);
            p.line_segment(
                [Pos2::new(x0 + i as f32 * step, y), Pos2::new(x0 + (i + 1) as f32 * step, y)],
                Stroke::new(2.6, col),
            );
        }
    }

    let text_pos = Pos2::new(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5 - if selected { 1.0 } else { 0.0 },
    );
    p.galley(text_pos, galley, TEXT_PRIMARY);

    response
}

/// Machined dark-glass rotary dial with glowing cyan-to-violet (or amber) LED arc ring.
/// Supports vertical drag (Shift for fine control), mouse wheel, and double-click reset.
#[allow(clippy::too_many_arguments)]
pub fn rotary_knob(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    value: &mut f64,
    range: RangeInclusive<f64>,
    default_val: f64,
    log_scale: bool,
    diameter: f32,
    arc_start: Color32,
    arc_end: Color32,
) -> Response {
    let min = *range.start();
    let max = *range.end();
    let id = ui.make_persistent_id(id_salt);
    let (rect, mut response) =
        ui.allocate_exact_size(Vec2::splat(diameter), Sense::click_and_drag());

    let to_norm = |v: f64| -> f32 {
        let clamped = v.clamp(min, max);
        if log_scale && min > 0.0 && max > min {
            ((clamped / min).ln() / (max / min).ln()).clamp(0.0, 1.0) as f32
        } else if (max - min).abs() > 1e-12 {
            ((clamped - min) / (max - min)).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    };

    let from_norm = |n: f32| -> f64 {
        let n = f64::from(n.clamp(0.0, 1.0));
        if log_scale && min > 0.0 && max > min {
            min * (max / min).powf(n)
        } else {
            min + n * (max - min)
        }
    };

    if response.double_clicked() {
        *value = default_val.clamp(min, max);
        response.mark_changed();
    }

    if response.dragged() {
        let fine = ui.input(|i| i.modifiers.shift);
        let sens = if fine { 0.0012 } else { 0.0055 };
        let delta = -response.drag_delta().y * sens;
        if delta.abs() > 0.0 {
            let new_norm = (to_norm(*value) + delta).clamp(0.0, 1.0);
            *value = from_norm(new_norm);
            response.mark_changed();
        }
    }

    if response.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.5 {
            let step = if scroll > 0.0 { 0.015 } else { -0.015 };
            let new_norm = (to_norm(*value) + step).clamp(0.0, 1.0);
            *value = from_norm(new_norm);
            response.mark_changed();
        }
    }

    let norm = to_norm(*value);
    let p = ui.painter();
    let center = rect.center();
    let outer_r = diameter * 0.46;
    let knob_r = diameter * 0.34;

    // 270-degree sweep from bottom-left (135 deg) clockwise to bottom-right (405 deg).
    let start_angle = 135.0_f32.to_radians();
    let sweep = 270.0_f32.to_radians();
    let track_steps = 36usize;

    // Background groove track.
    let mut track_pts = Vec::with_capacity(track_steps + 1);
    for i in 0..=track_steps {
        let a = start_angle + (i as f32 / track_steps as f32) * sweep;
        track_pts.push(Pos2::new(center.x + a.cos() * outer_r, center.y + a.sin() * outer_r));
    }
    p.add(Shape::line(
        track_pts,
        Stroke::new(3.2, Color32::from_rgba_unmultiplied(15, 21, 34, 230)),
    ));

    // Luminous gradient LED arc ring up to current value.
    let active_steps = ((norm * track_steps as f32).round() as usize).max(0);
    if active_steps >= 1 {
        for i in 0..active_steps {
            let t0 = i as f32 / track_steps as f32;
            let t1 = (i + 1) as f32 / track_steps as f32;
            let a0 = start_angle + t0 * sweep;
            let a1 = start_angle + t1 * sweep;
            let p0 = Pos2::new(center.x + a0.cos() * outer_r, center.y + a0.sin() * outer_r);
            let p1 = Pos2::new(center.x + a1.cos() * outer_r, center.y + a1.sin() * outer_r);
            let col = lerp_color(arc_start, arc_end, t1);
            // Soft outer glow + crisp core LED stroke.
            p.line_segment(
                [p0, p1],
                Stroke::new(6.0, Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 44)),
            );
            p.line_segment([p0, p1], Stroke::new(2.8, col));
        }
    }

    // Recessed dark bezel & machined circular cap.
    p.circle_filled(center, knob_r + 2.5, Color32::from_rgba_unmultiplied(8, 12, 20, 235));
    let cap_fill = if response.dragged() {
        Color32::from_rgb(38, 49, 72)
    } else if response.hovered() {
        Color32::from_rgb(33, 43, 64)
    } else {
        Color32::from_rgb(26, 34, 52)
    };
    p.circle_filled(center, knob_r, cap_fill);
    p.circle_stroke(
        center,
        knob_r,
        Stroke::new(
            1.2,
            if response.hovered() || response.dragged() {
                arc_start
            } else {
                Color32::from_rgba_unmultiplied(180, 205, 240, 62)
            },
        ),
    );
    // Inner top-light sheen circle.
    p.circle_filled(
        Pos2::new(center.x, center.y - knob_r * 0.16),
        knob_r * 0.62,
        Color32::from_rgba_unmultiplied(255, 255, 255, 10),
    );

    // Pointer indicator notch on dial face.
    let cur_angle = start_angle + norm * sweep;
    let tip = Pos2::new(
        center.x + cur_angle.cos() * (knob_r - 2.5),
        center.y + cur_angle.sin() * (knob_r - 2.5),
    );
    let inner = Pos2::new(
        center.x + cur_angle.cos() * (knob_r * 0.32),
        center.y + cur_angle.sin() * (knob_r * 0.32),
    );
    let pointer_col = lerp_color(arc_start, arc_end, norm);
    p.line_segment([inner, tip], Stroke::new(2.2, pointer_col));

    let _ = (id, PI);
    response
}

/// Labeled rotary knob channel cell: title above, machined knob in middle, crisp readout pill below.
#[allow(clippy::too_many_arguments)]
pub fn labeled_knob(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    readout: String,
    value: &mut f64,
    range: RangeInclusive<f64>,
    default_val: f64,
    log_scale: bool,
    arc_start: Color32,
    arc_end: Color32,
) -> bool {
    let mut changed = false;
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(label).size(10.0).strong().color(TEXT_MUTED));
        ui.add_space(2.0);
        if rotary_knob(
            ui,
            id_salt,
            value,
            range,
            default_val,
            log_scale,
            48.0,
            arc_start,
            arc_end,
        )
        .changed()
        {
            changed = true;
        }
        ui.add_space(2.0);
        egui::Frame::NONE
            .fill(GLASS_RECESSED)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(5))
            .inner_margin(egui::Margin::symmetric(6, 2))
            .show(ui, |ui| {
                ui.label(RichText::new(readout).size(10.5).strong().color(TEXT_PRIMARY));
            });
    });
    changed
}

/// Segmented studio LED meter bar with floating peak-hold LED segment.
#[allow(clippy::too_many_arguments)]
pub fn draw_segmented_led_meter(
    p: &egui::Painter,
    x: f32,
    top_y: f32,
    width: f32,
    height: f32,
    db: f32,
    peak_hold_db: f32,
    label: &str,
    is_gr: bool,
) {
    let segments = 26usize;
    let gap = 2.0_f32;
    let seg_h = ((height - gap * (segments as f32 - 1.0)) / segments as f32).max(2.0);

    let bg = Rect::from_min_size(Pos2::new(x - 1.0, top_y - 1.0), Vec2::new(width + 2.0, height + 2.0));
    p.rect_filled(bg, CornerRadius::same(3), Color32::from_rgba_unmultiplied(8, 12, 20, 175));

    if is_gr {
        // Gain Reduction lights top-down in luminous amber -> rose.
        let gr_frac = (db.abs() / 24.0).clamp(0.0, 1.0);
        let lit_count = (gr_frac * segments as f32).round() as usize;
        for i in 0..segments {
            let y = top_y + i as f32 * (seg_h + gap);
            let seg_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, seg_h));
            let t = i as f32 / (segments - 1) as f32;
            let on_col = lerp_color(ACCENT_AMBER, ACCENT_ROSE, t);
            let col = if i < lit_count {
                on_col
            } else {
                Color32::from_rgba_unmultiplied(on_col.r(), on_col.g(), on_col.b(), 20)
            };
            p.rect_filled(seg_rect, CornerRadius::same(1), col);
        }
    } else {
        // Audio peak lights bottom-up: cyan -> emerald -> amber -> crimson + floating peak-hold LED.
        let norm = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        let lit_count = (norm * segments as f32).round() as usize;
        let hold_norm = ((peak_hold_db + 60.0) / 60.0).clamp(0.0, 1.0);
        let hold_idx = if peak_hold_db > -58.0 {
            Some(((hold_norm * (segments - 1) as f32).round() as usize).min(segments - 1))
        } else {
            None
        };

        for i in 0..segments {
            // i = 0 is bottom segment, i = segments - 1 is top 0 dBFS segment.
            let y = top_y + (segments - 1 - i) as f32 * (seg_h + gap);
            let seg_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, seg_h));
            let frac = i as f32 / (segments - 1) as f32;
            let on_col = if frac < 0.45 {
                lerp_color(ACCENT_CYAN, ACCENT_EMERALD, frac / 0.45)
            } else if frac < 0.80 {
                lerp_color(ACCENT_EMERALD, ACCENT_AMBER, (frac - 0.45) / 0.35)
            } else {
                lerp_color(ACCENT_AMBER, ACCENT_ROSE, (frac - 0.80) / 0.20)
            };
            let is_lit = i < lit_count || hold_idx == Some(i);
            let col = if hold_idx == Some(i) && i >= lit_count {
                Color32::from_rgb(255, 224, 130)
            } else if is_lit {
                on_col
            } else {
                Color32::from_rgba_unmultiplied(on_col.r(), on_col.g(), on_col.b(), 20)
            };
            p.rect_filled(seg_rect, CornerRadius::same(1), col);
        }
    }

    p.text(
        Pos2::new(x + width * 0.5, top_y + height + 10.0),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(9.5),
        if is_gr { ACCENT_AMBER } else { TEXT_MUTED },
    );
}

/// Compact frosted glass pill button with subtle hover glow.
pub fn glass_chip_button(ui: &mut Ui, label: &str, selected: bool, dot_color: Option<Color32>) -> Response {
    let font = FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        font,
        if selected { Color32::WHITE } else { TEXT_PRIMARY },
    );
    let dot_space = if dot_color.is_some() { 14.0 } else { 0.0 };
    let desired = Vec2::new(galley.size().x + 16.0 + dot_space, 24.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    let p = ui.painter();

    let fill = if selected {
        Color32::from_rgba_unmultiplied(56, 189, 248, 42)
    } else if response.hovered() {
        Color32::from_rgba_unmultiplied(42, 56, 84, 210)
    } else {
        GLASS_CHIP
    };
    let stroke = if selected {
        Stroke::new(1.3, dot_color.unwrap_or(ACCENT_CYAN))
    } else {
        Stroke::new(1.0, BORDER_SUBTLE)
    };
    p.rect_filled(rect, CornerRadius::same(6), fill);
    p.rect_stroke(rect, CornerRadius::same(6), stroke, StrokeKind::Inside);

    let mut text_x = rect.left() + 8.0;
    if let Some(dc) = dot_color {
        let dot_rect = Rect::from_center_size(Pos2::new(rect.left() + 11.0, rect.center().y), Vec2::splat(7.0));
        p.rect_filled(dot_rect, CornerRadius::same(2), dc);
        text_x += 12.0;
    }

    p.galley(
        Pos2::new(text_x, rect.center().y - galley.size().y * 0.5),
        galley,
        TEXT_PRIMARY,
    );
    let _ = (BG_DEEP, SPECULAR_TOP, Id::NULL);
    response
}
