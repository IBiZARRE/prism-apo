use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use egui::{
    Color32, CornerRadius, Margin, Pos2, Rect, ResizeDirection, RichText, Sense, Stroke,
    StrokeKind, Vec2, ViewportCommand,
};
use prism_core::ipc::{PrismTelemetryShm, ShmHandle, TelemetrySnapshot, TELEMETRY_SHM_NAME};
use prism_core::{AppConfig, BackdropStyle, NamedProfile, PrismPaths};
use prism_plugins::{AudioBridgeServer, PluginRack};

use crate::audition::{AuditionEngine, AuditionSignal};
use crate::theme::{
    status_pill, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_ROSE, ACCENT_VIOLET,
    BORDER_SUBTLE, GLASS_CHIP, GLASS_RECESSED, GLASS_TOPBAR, SPECULAR_TOP, TEXT_MUTED,
    TEXT_PRIMARY,
};
use crate::ui::convolver_view::{show_convolver_view, ConvolverViewState};
use crate::ui::devices_view::{show_devices_view, DevicesViewState};
use crate::ui::dynamics_view::show_dynamics_view;
use crate::ui::eq_view::{show_eq_view, EqViewState};
use crate::ui::meters_panel::{show_meters_and_chain_panel, MeterHoldState};
use crate::ui::plugins_view::{show_plugins_view, PluginsViewState};
use crate::ui::surround_view::{show_surround_view, SurroundViewState};
use crate::widgets::{draw_prism_logo, paint_prism_backdrop, prism_tab_button, rotary_knob};
use crate::win_backdrop;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StudioTab {
    Equalizer,
    Convolver,
    Surround,
    Plugins,
    Dynamics,
    Devices,
}

impl StudioTab {
    const ALL: [StudioTab; 6] = [
        Self::Equalizer,
        Self::Convolver,
        Self::Surround,
        Self::Plugins,
        Self::Dynamics,
        Self::Devices,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Equalizer => "Parametric EQ",
            Self::Convolver => "FFT Convolver",
            Self::Surround => "7.1 Surround",
            Self::Plugins => "VST2 / VST3 Rack",
            Self::Dynamics => "Comp & Limiter",
            Self::Devices => "Windows Devices",
        }
    }
}

pub struct PrismStudioApp {
    paths: PrismPaths,
    config: AppConfig,
    telemetry_shm: Option<ShmHandle<PrismTelemetryShm>>,
    plugin_rack: PluginRack,
    _bridge_server: Option<AudioBridgeServer>,
    audition: AuditionEngine,
    active_tab: StudioTab,
    has_os_backdrop: bool,
    pending_backdrop_apply: bool,

    eq_state: EqViewState,
    convolver_state: ConvolverViewState,
    surround_state: SurroundViewState,
    plugins_state: PluginsViewState,
    devices_state: DevicesViewState,
    meter_hold: MeterHoldState,

    new_profile_name: String,
    dirty: bool,
    last_edit: Instant,
    last_heartbeat: u64,
    last_heartbeat_change: Instant,
    telemetry: TelemetrySnapshot,
}

impl PrismStudioApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let paths = PrismPaths::discover();
        let _ = paths.ensure_dirs();
        let config = AppConfig::load_or_default(&paths);
        if !paths.active_config_file.exists() {
            let _ = config.save(&paths);
        }

        let has_os_backdrop = win_backdrop::apply_backdrop(cc, config.backdrop_style);

        let telemetry_shm =
            ShmHandle::<PrismTelemetryShm>::open_or_create(TELEMETRY_SHM_NAME).ok();
        if let Some(ref shm) = telemetry_shm {
            shm.as_ref().init_in_place();
            shm.as_ref().fast_bypass.store(
                u32::from(config.rack.master_bypass),
                Ordering::Release,
            );
        }

        let plugin_rack = PluginRack::new(48_000, 1024);
        plugin_rack.sync_config(&config.rack.plugins);

        let bridge_server = AudioBridgeServer::start(plugin_rack.clone()).ok();
        let bridge_active = bridge_server.is_some();
        if let Some(ref shm) = telemetry_shm {
            shm.as_ref()
                .plugin_bridge_ready
                .store(u32::from(bridge_active), Ordering::Release);
        }

        let audition = AuditionEngine::new(&config.rack);
        let devices_state = DevicesViewState::new(&paths);

        let mut eq_state = EqViewState::default();
        eq_state.selected_band = config.rack.eq.bands.first().map(|b| b.id);

        let mut plugins_state = PluginsViewState::default();
        plugins_state.bridge_active = bridge_active;

        Self {
            paths,
            config,
            telemetry_shm,
            plugin_rack,
            _bridge_server: bridge_server,
            audition,
            active_tab: StudioTab::Equalizer,
            has_os_backdrop,
            pending_backdrop_apply: false,
            eq_state,
            convolver_state: ConvolverViewState::default(),
            surround_state: SurroundViewState::default(),
            plugins_state,
            devices_state,
            meter_hold: MeterHoldState::default(),
            new_profile_name: String::new(),
            dirty: false,
            last_edit: Instant::now(),
            last_heartbeat: 0,
            last_heartbeat_change: Instant::now() - Duration::from_secs(10),
            telemetry: TelemetrySnapshot::default(),
        }
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
        self.last_edit = Instant::now();
        self.audition.apply_config(&self.config.rack);
        if let Some(ref shm) = self.telemetry_shm {
            shm.as_ref().fast_bypass.store(
                u32::from(self.config.rack.master_bypass),
                Ordering::Release,
            );
        }
    }

    fn flush_config_if_needed(&mut self, force: bool) {
        if !self.dirty {
            return;
        }
        if !force && self.last_edit.elapsed() < Duration::from_millis(60) {
            return;
        }
        if self.config.save(&self.paths).is_ok() {
            if let Some(ref shm) = self.telemetry_shm {
                shm.as_ref().bump_config_generation();
            }
            self.dirty = false;
        }
    }

    fn poll_telemetry(&mut self) -> bool {
        let mut apo_online = false;
        if let Some(ref shm) = self.telemetry_shm {
            let snap = shm.as_ref().read_snapshot();
            if snap.apo_heartbeat != self.last_heartbeat {
                self.last_heartbeat = snap.apo_heartbeat;
                self.last_heartbeat_change = Instant::now();
            }
            if self.last_heartbeat > 0
                && self.last_heartbeat_change.elapsed() < Duration::from_secs(2)
            {
                apo_online = true;
                if self.audition.signal == AuditionSignal::Off {
                    self.telemetry = snap;
                }
            }
        }

        if let Some(aud_snap) = self.audition.step(&self.plugin_rack) {
            self.telemetry = aud_snap;
            return true;
        }

        apo_online
    }
}

impl eframe::App for PrismStudioApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.has_os_backdrop {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            [11.0 / 255.0, 15.0 / 255.0, 25.0 / 255.0, 1.0]
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if self.pending_backdrop_apply {
            self.has_os_backdrop = win_backdrop::apply_backdrop(frame, self.config.backdrop_style);
            self.pending_backdrop_apply = false;
        }

        // Keep native VST2/VST3 Win32 editor windows responsive.
        self.plugin_rack.poll_editors();

        let apo_live = self.poll_telemetry();
        self.flush_config_if_needed(false);

        if apo_live || self.audition.signal != AuditionSignal::Off {
            ui.ctx().request_repaint_after(Duration::from_millis(22));
        } else {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }

        // Paint the smoked Acrylic / sapphire-violet optical prism backdrop across the viewport.
        let full_rect = ui.max_rect();
        paint_prism_backdrop(ui.painter(), full_rect, self.has_os_backdrop);

        // Subtle crisp outer border around the frameless window.
        ui.painter().rect_stroke(
            full_rect,
            CornerRadius::ZERO,
            Stroke::new(1.0, BORDER_SUBTLE),
            StrokeKind::Inside,
        );

        let mut changed = false;
        let mut plugin_rack_changed = false;

        // =====================================================================
        // Top Frameless Acrylic Console Header + Module Tab Bar
        // =====================================================================
        egui::Panel::top("prism_top_bar")
            .frame(
                egui::Frame::NONE
                    .fill(GLASS_TOPBAR)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(14, 8)),
            )
            .show(ui, |ui| {
                // Row 1: Console Branding, DSP Active, Rotary Master Gain, Profile, Audition, Caption Buttons.
                let row_resp = ui.horizontal(|ui| {
                    // Optical Prism Triangle Logo + Brand Lockup.
                    draw_prism_logo(ui, 34.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(
                            RichText::new("PRISMAPO")
                                .size(17.5)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.label(
                            RichText::new("v0.2 MASTERING STUDIO")
                                .size(9.0)
                                .strong()
                                .color(TEXT_MUTED),
                        );
                    });

                    ui.add_space(6.0);

                    // Illuminated Hardware-Glass DSP Active / Bypass Push-Button.
                    let bypass = self.config.rack.master_bypass;
                    let dsp_color = if bypass { ACCENT_ROSE } else { ACCENT_EMERALD };
                    let dsp_fill = Color32::from_rgba_unmultiplied(
                        dsp_color.r(),
                        dsp_color.g(),
                        dsp_color.b(),
                        38,
                    );
                    let dsp_btn = egui::Button::new(
                        RichText::new(if bypass { "BYPASSED" } else { "DSP ACTIVE" })
                            .size(11.5)
                            .strong()
                            .color(dsp_color),
                    )
                    .fill(dsp_fill)
                    .stroke(Stroke::new(1.2, dsp_color))
                    .corner_radius(CornerRadius::same(7))
                    .min_size(Vec2::new(92.0, 28.0));
                    if ui.add(dsp_btn).clicked() {
                        self.config.rack.master_bypass = !bypass;
                        changed = true;
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Machined Rotary MASTER GAIN Dial + Readout Pill.
                    ui.label(
                        RichText::new("MASTER GAIN")
                            .size(10.5)
                            .strong()
                            .color(TEXT_MUTED),
                    );
                    if rotary_knob(
                        ui,
                        "master_gain_knob",
                        &mut self.config.rack.master_gain_db,
                        -24.0..=12.0,
                        0.0,
                        false,
                        44.0,
                        ACCENT_CYAN,
                        ACCENT_VIOLET,
                    )
                    .on_hover_text("Drag vertically to adjust Master Gain (Shift = fine, double-click = 0.0 dB)")
                    .changed()
                    {
                        changed = true;
                    }
                    egui::Frame::NONE
                        .fill(GLASS_RECESSED)
                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!("{:+.1} dB", self.config.rack.master_gain_db))
                                    .size(11.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                        });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Profile Switcher + Save / Save As.
                    egui::Frame::NONE
                        .fill(GLASS_RECESSED)
                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("PROFILE:")
                                        .size(10.0)
                                        .strong()
                                        .color(TEXT_MUTED),
                                );
                                let active_name = self.config.active_profile.clone();
                                egui::ComboBox::from_id_salt("global_profile_picker")
                                    .width(175.0)
                                    .truncate()
                                    .selected_text(&active_name)
                                    .show_ui(ui, |ui| {
                                        let profiles = self.config.saved_profiles.clone();
                                        for prof in profiles {
                                            if ui
                                                .selectable_label(prof.name == active_name, &prof.name)
                                                .clicked()
                                            {
                                                self.config.active_profile = prof.name;
                                                self.config.rack = prof.rack;
                                                self.eq_state.selected_band =
                                                    self.config.rack.eq.bands.first().map(|b| b.id);
                                                changed = true;
                                                plugin_rack_changed = true;
                                            }
                                        }
                                    });

                                if ui
                                    .button(RichText::new("SAVE").size(10.5).strong())
                                    .on_hover_text("Overwrite active profile")
                                    .clicked()
                                {
                                    let name = self.config.active_profile.clone();
                                    if let Some(p) = self
                                        .config
                                        .saved_profiles
                                        .iter_mut()
                                        .find(|p| p.name == name)
                                    {
                                        p.rack = self.config.rack.clone();
                                    } else {
                                        self.config.saved_profiles.push(NamedProfile {
                                            name,
                                            rack: self.config.rack.clone(),
                                        });
                                    }
                                    changed = true;
                                }

                                ui.menu_button(RichText::new("SAVE AS…").size(10.5).strong(), |ui| {
                                    ui.label("New Profile Name:");
                                    ui.text_edit_singleline(&mut self.new_profile_name);
                                    if ui.button("Create Profile").clicked() {
                                        let clean = self.new_profile_name.trim().to_string();
                                        if !clean.is_empty() {
                                            self.config.saved_profiles.retain(|p| p.name != clean);
                                            self.config.saved_profiles.push(NamedProfile {
                                                name: clean.clone(),
                                                rack: self.config.rack.clone(),
                                            });
                                            self.config.active_profile = clean;
                                            self.new_profile_name.clear();
                                            changed = true;
                                            ui.close();
                                        }
                                    }
                                });
                            });
                        });

                    // Right side: Backdrop Style + Audition + Native Windows 11 Caption Buttons.
                    let right_resp = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Frameless Windows 11 Caption Buttons (Close, Maximize/Restore, Minimize).
                        show_window_caption_buttons(ui);

                        ui.add_space(6.0);

                        // Live Windows 11 Backdrop Glass Switcher (Acrylic / Mica / Mica Alt / Solid).
                        egui::ComboBox::from_id_salt("backdrop_style_picker")
                            .width(92.0)
                            .truncate()
                            .selected_text(self.config.backdrop_style.label())
                            .show_ui(ui, |ui| {
                                for style in BackdropStyle::ALL {
                                    if ui
                                        .selectable_value(
                                            &mut self.config.backdrop_style,
                                            style,
                                            style.label(),
                                        )
                                        .changed()
                                    {
                                        self.pending_backdrop_apply = true;
                                        changed = true;
                                    }
                                }
                            });

                        ui.add_space(6.0);

                        // Audition Test Signal Selector.
                        egui::ComboBox::from_id_salt("audition_signal_picker")
                            .width(135.0)
                            .truncate()
                            .selected_text(self.audition.signal.label())
                            .show_ui(ui, |ui| {
                                for sig in AuditionSignal::ALL {
                                    ui.selectable_value(
                                        &mut self.audition.signal,
                                        sig,
                                        sig.label(),
                                    );
                                }
                            });

                        // Remaining empty space acts as the frameless window drag bar without overlapping any button!
                        let rem = ui.available_size();
                        if rem.x > 4.0 {
                            let (_, drag_resp) = ui.allocate_exact_size(
                                Vec2::new(rem.x, 38.0),
                                Sense::click_and_drag(),
                            );
                            if drag_resp.double_clicked() {
                                let is_max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
                                ui.ctx()
                                    .send_viewport_cmd(ViewportCommand::Maximized(!is_max));
                            } else if drag_resp.drag_started_by(egui::PointerButton::Primary) {
                                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
                            }
                        }
                    });
                    let _ = right_resp;
                });

                let _ = row_resp;

                ui.add_space(6.0);
                // Delicate top-strip divider line.
                let sep_y = ui.cursor().top();
                ui.painter().line_segment(
                    [Pos2::new(full_rect.left() + 12.0, sep_y), Pos2::new(full_rect.right() - 12.0, sep_y)],
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(148, 176, 220, 28)),
                );
                ui.add_space(6.0);

                // Row 2: Prism Gradient-Underlined Studio Tabs + APO LIVE Status Pill.
                ui.horizontal(|ui| {
                    for tab in StudioTab::ALL {
                        let selected = self.active_tab == tab;
                        if prism_tab_button(ui, tab.label(), selected).clicked() {
                            self.active_tab = tab;
                            if tab == StudioTab::Devices {
                                self.devices_state.refresh(&self.paths);
                            }
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.audition.signal != AuditionSignal::Off {
                            status_pill(
                                ui,
                                &format!("AUDITION LIVE  •  {} kHz", self.telemetry.sample_rate / 1000),
                                ACCENT_CYAN,
                            );
                        } else if apo_live {
                            status_pill(
                                ui,
                                &format!(
                                    "APO LIVE  •  {} kHz  •  {:.1}% CPU",
                                    self.telemetry.sample_rate / 1000,
                                    self.telemetry.cpu_load_pct
                                ),
                                ACCENT_EMERALD,
                            );
                        } else {
                            status_pill(ui, "APO STANDBY  •  48 kHz", ACCENT_AMBER);
                        }
                    });
                });
            });

        // =====================================================================
        // Right Translucent Acrylic Meter Bridge & Signal Chain Sidebar
        // =====================================================================
        egui::Panel::right("prism_meters_sidebar")
            .resizable(false)
            .exact_size(264.0)
            .frame(
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(12, 16, 28, 125))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(Margin::same(11)),
            )
            .show(ui, |ui| {
                if show_meters_and_chain_panel(
                    ui,
                    &mut self.config.rack,
                    &self.telemetry,
                    &mut self.meter_hold,
                    apo_live || self.audition.signal != AuditionSignal::Off,
                ) {
                    changed = true;
                }
            });

        // =====================================================================
        // Main Transparent Glass Workspace
        // =====================================================================
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(Margin::same(12)),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| match self.active_tab {
                    StudioTab::Equalizer => {
                        if show_eq_view(
                            ui,
                            &mut self.config.rack.eq,
                            &self.telemetry,
                            &mut self.eq_state,
                        ) {
                            changed = true;
                        }
                    }
                    StudioTab::Convolver => {
                        if show_convolver_view(
                            ui,
                            &mut self.config.rack.convolver,
                            &self.paths,
                            &mut self.convolver_state,
                        ) {
                            changed = true;
                        }
                    }
                    StudioTab::Surround => {
                        if show_surround_view(
                            ui,
                            &mut self.config.rack.surround,
                            &self.telemetry,
                            &self.paths,
                            &mut self.surround_state,
                        ) {
                            changed = true;
                        }
                    }
                    StudioTab::Plugins => {
                        if show_plugins_view(
                            ui,
                            &mut self.config.rack.plugins,
                            &self.plugin_rack,
                            &mut self.plugins_state,
                        ) {
                            changed = true;
                            plugin_rack_changed = true;
                        }
                    }
                    StudioTab::Dynamics => {
                        if show_dynamics_view(ui, &mut self.config.rack.dynamics, &self.telemetry) {
                            changed = true;
                        }
                    }
                    StudioTab::Devices => {
                        if show_devices_view(
                            ui,
                            &mut self.config,
                            &self.paths,
                            &mut self.devices_state,
                        ) {
                            changed = true;
                        }
                    }
                });
            });

        // Invisible thin resize handles along all outer edges for the borderless window.
        handle_borderless_resize(ui, full_rect);

        if plugin_rack_changed {
            self.plugin_rack.sync_config(&self.config.rack.plugins);
        }
        if changed {
            self.mark_dirty();
        }
        let _ = (GLASS_CHIP, SPECULAR_TOP);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.flush_config_if_needed(true);
        if let Some(ref shm) = self.telemetry_shm {
            shm.as_ref().plugin_bridge_ready.store(0, Ordering::Release);
        }
    }
}

/// Minimal native Windows 11-style caption controls (`—`, `□`, `✕`).
fn show_window_caption_buttons(ui: &mut egui::Ui) {
    let is_max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let btn_size = Vec2::new(28.0, 24.0);

    // Close button (rightmost in right_to_left layout).
    let (close_rect, close_resp) = ui.allocate_exact_size(btn_size, Sense::click());
    if close_resp.hovered() {
        ui.painter().rect_filled(
            close_rect,
            CornerRadius::same(5),
            Color32::from_rgba_unmultiplied(232, 17, 35, 220),
        );
    }
    let c = close_rect.center();
    let s = Stroke::new(1.3, if close_resp.hovered() { Color32::WHITE } else { TEXT_MUTED });
    ui.painter().line_segment([Pos2::new(c.x - 4.5, c.y - 4.5), Pos2::new(c.x + 4.5, c.y + 4.5)], s);
    ui.painter().line_segment([Pos2::new(c.x + 4.5, c.y - 4.5), Pos2::new(c.x - 4.5, c.y + 4.5)], s);
    if close_resp.clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
    }

    // Maximize / Restore button.
    let (max_rect, max_resp) = ui.allocate_exact_size(btn_size, Sense::click());
    if max_resp.hovered() {
        ui.painter().rect_filled(
            max_rect,
            CornerRadius::same(5),
            Color32::from_rgba_unmultiplied(255, 255, 255, 22),
        );
    }
    let mc = max_rect.center();
    let ms = Stroke::new(1.2, if max_resp.hovered() { Color32::WHITE } else { TEXT_MUTED });
    ui.painter().rect_stroke(
        Rect::from_center_size(mc, Vec2::splat(9.0)),
        CornerRadius::same(1),
        ms,
        StrokeKind::Inside,
    );
    if max_resp.clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!is_max));
    }

    // Minimize button.
    let (min_rect, min_resp) = ui.allocate_exact_size(btn_size, Sense::click());
    if min_resp.hovered() {
        ui.painter().rect_filled(
            min_rect,
            CornerRadius::same(5),
            Color32::from_rgba_unmultiplied(255, 255, 255, 22),
        );
    }
    let ic = min_rect.center();
    let is = Stroke::new(1.3, if min_resp.hovered() { Color32::WHITE } else { TEXT_MUTED });
    ui.painter().line_segment([Pos2::new(ic.x - 4.5, ic.y + 1.0), Pos2::new(ic.x + 4.5, ic.y + 1.0)], is);
    if min_resp.clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

/// Enable dragging window borders/corners on our borderless custom Windows 11 window.
fn handle_borderless_resize(ui: &mut egui::Ui, rect: Rect) {
    let is_max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    if is_max {
        return;
    }
    let edge = 5.0;
    let zones: [(Rect, ResizeDirection, egui::CursorIcon); 8] = [
        (
            Rect::from_min_max(rect.left_top(), Pos2::new(rect.left() + edge, rect.top() + edge)),
            ResizeDirection::NorthWest,
            egui::CursorIcon::ResizeNwSe,
        ),
        (
            Rect::from_min_max(Pos2::new(rect.right() - edge, rect.top()), Pos2::new(rect.right(), rect.top() + edge)),
            ResizeDirection::NorthEast,
            egui::CursorIcon::ResizeNeSw,
        ),
        (
            Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - edge), Pos2::new(rect.left() + edge, rect.bottom())),
            ResizeDirection::SouthWest,
            egui::CursorIcon::ResizeNeSw,
        ),
        (
            Rect::from_min_max(Pos2::new(rect.right() - edge, rect.bottom() - edge), rect.right_bottom()),
            ResizeDirection::SouthEast,
            egui::CursorIcon::ResizeNwSe,
        ),
        (
            Rect::from_min_max(Pos2::new(rect.left() + edge, rect.top()), Pos2::new(rect.right() - edge, rect.top() + edge)),
            ResizeDirection::North,
            egui::CursorIcon::ResizeVertical,
        ),
        (
            Rect::from_min_max(Pos2::new(rect.left() + edge, rect.bottom() - edge), Pos2::new(rect.right() - edge, rect.bottom())),
            ResizeDirection::South,
            egui::CursorIcon::ResizeVertical,
        ),
        (
            Rect::from_min_max(Pos2::new(rect.left(), rect.top() + edge), Pos2::new(rect.left() + edge, rect.bottom() - edge)),
            ResizeDirection::West,
            egui::CursorIcon::ResizeHorizontal,
        ),
        (
            Rect::from_min_max(Pos2::new(rect.right() - edge, rect.top() + edge), Pos2::new(rect.right(), rect.bottom() - edge)),
            ResizeDirection::East,
            egui::CursorIcon::ResizeHorizontal,
        ),
    ];

    for (idx, (zrect, dir, icon)) in zones.into_iter().enumerate() {
        let resp = ui.interact(zrect, ui.scope_id().with(("win_resize", idx)), Sense::drag());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(icon);
        }
        if resp.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}
