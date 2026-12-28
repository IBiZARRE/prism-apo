use egui::{Color32, CornerRadius, Margin, RichText, Stroke, Style, Ui, Visuals};

pub const BG_DEEP: Color32 = Color32::from_rgb(13, 16, 23);
pub const BG_PANEL: Color32 = Color32::from_rgb(19, 24, 34);
pub const BG_CARD: Color32 = Color32::from_rgb(25, 31, 45);
pub const BG_CARD_ALT: Color32 = Color32::from_rgb(31, 39, 56);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(46, 57, 78);

pub const ACCENT_CYAN: Color32 = Color32::from_rgb(56, 189, 248);
pub const ACCENT_INDIGO: Color32 = Color32::from_rgb(129, 140, 248);
pub const ACCENT_EMERALD: Color32 = Color32::from_rgb(52, 211, 153);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(251, 191, 36);
pub const ACCENT_ROSE: Color32 = Color32::from_rgb(248, 113, 113);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 242, 250);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(148, 163, 184);

pub fn apply_studio_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    let mut style: Style = (*ctx.style_of(egui::Theme::Dark)).clone();
    let mut visuals = Visuals::dark();

    visuals.dark_mode = true;
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_DEEP;
    visuals.extreme_bg_color = BG_DEEP;
    visuals.faint_bg_color = BG_CARD;
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(56, 189, 248, 60);
    visuals.selection.stroke = Stroke::new(1.5, ACCENT_CYAN);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = BG_CARD_ALT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(41, 52, 74);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT_CYAN);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.2, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = Color32::from_rgb(30, 64, 95);
    visuals.widgets.active.bg_stroke = Stroke::new(1.5, ACCENT_CYAN);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.slider_width = 170.0;
    ctx.set_style_of(egui::Theme::Dark, style);
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
}

pub fn status_pill(ui: &mut Ui, text: &str, color: Color32) {
    let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 32);
    egui::Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0, color))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).strong().color(color));
        });
}

pub fn db_meter_color(db: f32) -> Color32 {
    if db >= -1.0 {
        ACCENT_ROSE
    } else if db >= -9.0 {
        ACCENT_AMBER
    } else {
        ACCENT_EMERALD
    }
}
