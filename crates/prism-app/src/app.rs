use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use egui::{Margin, RichText, Stroke};
use prism_core::ipc::{PrismTelemetryShm, ShmHandle, TelemetrySnapshot, TELEMETRY_SHM_NAME};
use prism_core::{AppConfig, NamedProfile, PrismPaths};
use prism_plugins::{AudioBridgeServer, PluginRack};

use crate::audition::{AuditionEngine, AuditionSignal};
use crate::theme::{
    status_pill, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_ROSE, BG_DEEP, BG_PANEL,
    BORDER_SUBTLE, TEXT_MUTED, TEXT_PRIMARY,
};
use crate::ui::convolver_view::{show_convolver_view, ConvolverViewState};
use crate::ui::devices_view::{show_devices_view, DevicesViewState};
use crate::ui::dynamics_view::show_dynamics_view;
use crate::ui::eq_view::{show_eq_view, EqViewState};
use crate::ui::meters_panel::show_meters_and_chain_panel;
use crate::ui::plugins_view::{show_plugins_view, PluginsViewState};
use crate::ui::surround_view::{show_surround_view, SurroundViewState};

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

    eq_state: EqViewState,
    convolver_state: ConvolverViewState,
    surround_state: SurroundViewState,
    plugins_state: PluginsViewState,
    devices_state: DevicesViewState,

    new_profile_name: String,
    dirty: bool,
    last_edit: Instant,
    last_heartbeat: u64,
    last_heartbeat_change: Instant,
    telemetry: TelemetrySnapshot,
}

impl PrismStudioApp {
    pub fn new() -> Self {
        let paths = PrismPaths::discover();
        let _ = paths.ensure_dirs();
        let config = AppConfig::load_or_default(&paths);
        // Ensure active_config.json exists on disk for prism_apo.dll on first launch.
        if !paths.active_config_file.exists() {
            let _ = config.save(&paths);
        }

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
            eq_state: EqViewState::default(),
            convolver_state: ConvolverViewState::default(),
            surround_state: SurroundViewState::default(),
            plugins_state,
            devices_state,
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
            if self.last_heartbeat > 0 && self.last_heartbeat_change.elapsed() < Duration::from_secs(2)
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
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Keep native VST2/VST3 Win32 editor windows responsive.
        self.plugin_rack.poll_editors();

        let apo_live = self.poll_telemetry();
        self.flush_config_if_needed(false);

        // Request smooth ~45 FPS repaint when audio or audition is running, else ~5 FPS idle.
        if apo_live || self.audition.signal != AuditionSignal::Off {
            ui.ctx().request_repaint_after(Duration::from_millis(22));
        } else {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }

        let mut changed = false;
        let mut plugin_rack_changed = false;

        // Top Mastering Console Header Bar.
        egui::Panel::top("prism_top_bar")
            .frame(
                egui::Frame::NONE
                    .fill(BG_DEEP)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(14, 10)),
            )
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("PRISMAPO")
                            .size(18.0)
                            .strong()
                            .color(ACCENT_CYAN),
                    );
                    ui.label(
                        RichText::new("v0.1 Studio")
                            .size(11.5)
                            .color(TEXT_MUTED),
                    );

                    ui.separator();

                    // Master Bypass Power Toggle.
                    let bypass = self.config.rack.master_bypass;
                    let btn_text = if bypass {
                        RichText::new("● BYPASSED").strong().color(ACCENT_ROSE)
                    } else {
                        RichText::new("● DSP ACTIVE").strong().color(ACCENT_EMERALD)
                    };
                    if ui.button(btn_text).clicked() {
                        self.config.rack.master_bypass = !bypass;
                        changed = true;
                    }

                    // Master Output Gain.
                    ui.label(RichText::new("Master:").size(12.0).color(TEXT_MUTED));
                    if ui
                        .add(
                            egui::Slider::new(&mut self.config.rack.master_gain_db, -24.0..=12.0)
                                .suffix(" dB")
                                .fixed_decimals(1),
                        )
                        .changed()
                    {
                        changed = true;
                    }

                    ui.separator();

                    // Profile Selector.
                    ui.label(RichText::new("Profile:").size(12.0).color(TEXT_MUTED));
                    let active_name = self.config.active_profile.clone();
                    egui::ComboBox::from_id_salt("global_profile_picker")
                        .width(210.0)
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
                                    changed = true;
                                    plugin_rack_changed = true;
                                }
                            }
                        });

                    if ui
                        .button("Save")
                        .on_hover_text("Overwrite the currently selected profile with your changes")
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

                    ui.menu_button("Save As…", |ui| {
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

                    // Live APO status badge on the right.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.audition.signal != AuditionSignal::Off {
                            status_pill(ui, "Audition Generator Active", ACCENT_CYAN);
                        } else if apo_live {
                            status_pill(
                                ui,
                                &format!(
                                    "APO LIVE • {} Hz • {:.1}% CPU",
                                    self.telemetry.sample_rate, self.telemetry.cpu_load_pct
                                ),
                                ACCENT_EMERALD,
                            );
                        } else {
                            status_pill(ui, "APO Standby (Idle)", ACCENT_AMBER);
                        }
                    });
                });

                ui.add_space(6.0);

                // Module Navigation Tabs + Built-in Test Signal Selector.
                ui.horizontal_wrapped(|ui| {
                    for tab in StudioTab::ALL {
                        let selected = self.active_tab == tab;
                        let text = RichText::new(tab.label())
                            .size(13.0)
                            .strong()
                            .color(if selected { ACCENT_CYAN } else { TEXT_PRIMARY });
                        if ui.selectable_label(selected, text).clicked() {
                            self.active_tab = tab;
                            if tab == StudioTab::Devices {
                                self.devices_state.refresh(&self.paths);
                            }
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        egui::ComboBox::from_id_salt("audition_signal_picker")
                            .width(210.0)
                            .selected_text(self.audition.signal.label())
                            .show_ui(ui, |ui| {
                                for sig in AuditionSignal::ALL {
                                    ui.selectable_value(&mut self.audition.signal, sig, sig.label());
                                }
                            });
                        ui.label(RichText::new("Audition:").size(11.5).color(TEXT_MUTED));
                    });
                });
            });

        // Right-hand Live Meters & Signal Chain Sidebar.
        egui::Panel::right("prism_meters_sidebar")
            .resizable(false)
            .exact_size(255.0)
            .frame(
                egui::Frame::NONE
                    .fill(BG_PANEL)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(Margin::same(10)),
            )
            .show(ui, |ui| {
                if show_meters_and_chain_panel(
                    ui,
                    &mut self.config.rack,
                    &self.telemetry,
                    apo_live || self.audition.signal != AuditionSignal::Off,
                ) {
                    changed = true;
                }
            });

        // Main Workspace Area.
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(BG_PANEL)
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

        if plugin_rack_changed {
            self.plugin_rack.sync_config(&self.config.rack.plugins);
        }
        if changed {
            self.mark_dirty();
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.flush_config_if_needed(true);
        if let Some(ref shm) = self.telemetry_shm {
            shm.as_ref().plugin_bridge_ready.store(0, Ordering::Release);
        }
    }
}
