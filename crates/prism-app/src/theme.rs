use egui::{Color32, CornerRadius, Margin, RichText, Stroke, Style, Ui, Visuals};

pub const BG_DEEP: Color32 = Color32::from_rgb(10, 14, 23);

/// Translucent smoked Acrylic frosted glass surface fills.
pub const GLASS_WINDOW_TINT: Color32 = Color32::from_rgba_unmultiplied_const(12, 16, 26, 178);
pub const GLASS_TOPBAR: Color32 = Color32::from_rgba_unmultiplied_const(13, 18, 30, 198);
pub const GLASS_CARD: Color32 = Color32::from_rgba_unmultiplied_const(22, 30, 47, 172);
pub const GLASS_RECESSED: Color32 = Color32::from_rgba_unmultiplied_const(10, 14, 24, 212);
pub const GLASS_CHIP: Color32 = Color32::from_rgba_unmultiplied_const(26, 35, 54, 195);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgba_unmultiplied_const(148, 176, 220, 40);
pub const BORDER_STRONG: Color32 = Color32::from_rgba_unmultiplied_const(148, 176, 220, 68);
pub const SPECULAR_TOP: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 30);

pub const ACCENT_CYAN: Color32 = Color32::from_rgb(56, 204, 255);
pub const ACCENT_VIOLET: Color32 = Color32::from_rgb(168, 85, 247);
pub const ACCENT_MAGENTA: Color32 = Color32::from_rgb(217, 70, 239);
pub const ACCENT_EMERALD: Color32 = Color32::from_rgb(52, 211, 153);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(251, 191, 36);
pub const ACCENT_ROSE: Color32 = Color32::from_rgb(248, 113, 113);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 243, 252);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(148, 163, 189);

pub fn apply_studio_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    let mut style: Style = (*ctx.style_of(egui::Theme::Dark)).clone();
    let mut visuals = Visuals::dark();

    visuals.dark_mode = true;
    visuals.panel_fill = Color32::TRANSPARENT;
    visuals.window_fill = Color32::from_rgba_unmultiplied(16, 22, 36, 244);
    visuals.window_stroke = Stroke::new(1.0, BORDER_STRONG);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.extreme_bg_color = GLASS_RECESSED;
    visuals.faint_bg_color = Color32::from_rgba_unmultiplied(255, 255, 255, 8);
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(56, 204, 255, 52);
    visuals.selection.stroke = Stroke::new(1.2, ACCENT_CYAN);

    visuals.widgets.noninteractive.bg_fill = GLASS_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(7);

    visuals.widgets.inactive.bg_fill = GLASS_CHIP;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(7);

    visuals.widgets.hovered.bg_fill = Color32::from_rgba_unmultiplied(44, 58, 86, 220);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(56, 204, 255, 175));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.1, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(7);

    visuals.widgets.active.bg_fill = Color32::from_rgba_unmultiplied(36, 68, 104, 230);
    visuals.widgets.active.bg_stroke = Stroke::new(1.4, ACCENT_CYAN);
    visuals.widgets.active.fg_stroke = Stroke::new(1.4, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(7);

    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 18,
        spread: 0,
        color: Color32::from_rgba_unmultiplied(0, 0, 0, 140),
    };

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.slider_width = 160.0;
    ctx.set_style_of(egui::Theme::Dark, style);
}

/// Frosted Acrylic glass card frame with subtle border and generous internal padding.
pub fn card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(GLASS_CARD)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
}

/// Render a frosted Acrylic glass card with a 1px top-edge specular light reflection.
pub fn acrylic_card<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    let resp = card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        add_contents(ui)
    });
    let r = resp.response.rect;
    let p = ui.painter();
    p.line_segment(
        [
            egui::Pos2::new(r.left() + 10.0, r.top() + 0.75),
            egui::Pos2::new(r.right() - 10.0, r.top() + 0.75),
        ],
        Stroke::new(1.0, SPECULAR_TOP),
    );
    resp
}

pub fn status_pill(ui: &mut Ui, text: &str, color: Color32) {
    let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 28);
    let border = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 150);
    egui::Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(9, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).strong().color(color));
        });
}

/// Smooth RGBA linear interpolation between two colors.
#[inline]
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 * inv + b.r() as f32 * t).round() as u8,
        (a.g() as f32 * inv + b.g() as f32 * t).round() as u8,
        (a.b() as f32 * inv + b.b() as f32 * t).round() as u8,
        (a.a() as f32 * inv + b.a() as f32 * t).round() as u8,
    )
}
