use std::time::{Duration, Instant};

use egui::{CornerRadius, RichText, Stroke, Ui};
use prism_apo::{
    enumerate_render_endpoints, install_prism_apo_on_endpoint, is_process_elevated,
    launch_elevated_action, locate_source_apo_dll, restart_windows_audio_service,
    uninstall_prism_apo_from_endpoint, ApoInstallMode, AudioEndpointInfo, EndpointApoStatus,
};
use prism_core::{AppConfig, PrismPaths};

use crate::theme::{
    acrylic_card, status_pill, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_ROSE,
    BORDER_SUBTLE, GLASS_RECESSED, TEXT_MUTED,
};

pub struct DevicesViewState {
    pub endpoints: Vec<AudioEndpointInfo>,
    pub selected_mode: ApoInstallMode,
    pub status_msg: Option<String>,
    pub is_elevated: bool,
    pub last_refresh: Instant,
    pub waiting_elevated_poll: Option<Instant>,
}

impl DevicesViewState {
    pub fn new(paths: &PrismPaths) -> Self {
        let endpoints = enumerate_render_endpoints(paths).unwrap_or_default();
        Self {
            endpoints,
            selected_mode: ApoInstallMode::SfxEfx,
            status_msg: None,
            is_elevated: is_process_elevated(),
            last_refresh: Instant::now(),
            waiting_elevated_poll: None,
        }
    }

    pub fn refresh(&mut self, paths: &PrismPaths) {
        self.is_elevated = is_process_elevated();
        match enumerate_render_endpoints(paths) {
            Ok(list) => self.endpoints = list,
            Err(e) => self.status_msg = Some(format!("Endpoint enumeration failed: {e}")),
        }
        self.last_refresh = Instant::now();
    }

    pub fn poll_elevated_result(&mut self, paths: &PrismPaths) {
        let Some(started) = self.waiting_elevated_poll else {
            return;
        };
        let result_file = paths.logs_dir.join("last_elevated_result.txt");
        if let Ok(text) = std::fs::read_to_string(&result_file) {
            let trimmed = text.trim().to_string();
            if !trimmed.is_empty() {
                self.status_msg = Some(trimmed);
                let _ = std::fs::remove_file(&result_file);
                self.waiting_elevated_poll = None;
                self.refresh(paths);
                return;
            }
        }
        if started.elapsed() > Duration::from_secs(25) {
            self.waiting_elevated_poll = None;
            self.refresh(paths);
        }
    }
}

pub fn show_devices_view(
    ui: &mut Ui,
    app_cfg: &mut AppConfig,
    paths: &PrismPaths,
    state: &mut DevicesViewState,
) -> bool {
    let mut config_changed = false;
    state.poll_elevated_result(paths);

    let dll_path = locate_source_apo_dll(paths);

    acrylic_card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("WINDOWS AUDIO APO DEVICE MANAGER")
                    .strong()
                    .size(13.0)
                    .color(ACCENT_CYAN),
            );
            if state.is_elevated {
                status_pill(ui, "Administrator", ACCENT_EMERALD);
            } else {
                status_pill(ui, "Standard User (Auto-UAC on Install)", ACCENT_AMBER);
            }
            if dll_path.is_some() {
                status_pill(ui, "prism_apo.dll Ready", ACCENT_EMERALD);
            } else {
                status_pill(ui, "prism_apo.dll Not Found", ACCENT_ROSE);
            }
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "PrismAPO backs up each device's original OEM FxProperties to C:\\ProgramData\\PrismAPO\\backups\\ before editing and stages prism_apo.dll with NT AUTHORITY\\LOCAL SERVICE permissions so Windows Audio (audiodg.exe) loads reliably even when launching portable prism-apo.exe from Downloads.",
            )
            .size(11.5)
            .color(TEXT_MUTED),
        );
        ui.add_space(8.0);

        ui.horizontal_wrapped(|ui| {
            ui.label("Install Architecture:");
            egui::ComboBox::from_id_salt("apo_install_mode")
                .width(260.0)
                .selected_text(state.selected_mode.label())
                .show_ui(ui, |ui| {
                    for mode in [
                        ApoInstallMode::SfxEfx,
                        ApoInstallMode::SfxMfx,
                        ApoInstallMode::LfxGfx,
                    ] {
                        ui.selectable_value(&mut state.selected_mode, mode, mode.label());
                    }
                });

            if ui.button("Refresh Devices").clicked() {
                state.refresh(paths);
                state.status_msg = Some("Refreshed active Windows render endpoints.".into());
            }

            if ui.button("Restart Windows Audio (Audiosrv)").clicked() {
                if state.is_elevated {
                    match restart_windows_audio_service() {
                        Ok(()) => {
                            state.status_msg =
                                Some("Restarted Windows Audio service (Audiosrv).".into());
                        }
                        Err(e) => state.status_msg = Some(format!("Restart failed: {e}")),
                    }
                } else {
                    let _ = std::fs::remove_file(paths.logs_dir.join("last_elevated_result.txt"));
                    match launch_elevated_action("--elevated-restart-audio") {
                        Ok(()) => {
                            state.waiting_elevated_poll = Some(Instant::now());
                            state.status_msg =
                                Some("Requested UAC elevation to restart Audiosrv…".into());
                        }
                        Err(e) => state.status_msg = Some(format!("Elevation failed: {e}")),
                    }
                }
            }
        });

        if let Some(ref msg) = state.status_msg {
            ui.add_space(4.0);
            let color = if msg.starts_with("ERR") || msg.contains("failed") {
                ACCENT_ROSE
            } else {
                ACCENT_EMERALD
            };
            ui.label(RichText::new(msg).size(12.0).color(color));
        }
    });

    ui.add_space(8.0);

    acrylic_card(ui, |ui| {
        ui.label(
            RichText::new(format!(
                "ACTIVE PLAYBACK ENDPOINTS ({})",
                state.endpoints.len()
            ))
            .size(11.5)
            .strong()
            .color(ACCENT_CYAN),
        );
        ui.add_space(6.0);

        let endpoints_snapshot = state.endpoints.clone();
        egui::ScrollArea::vertical()
            .max_height(470.0)
            .show(ui, |ui| {
                for ep in &endpoints_snapshot {
                    egui::Frame::NONE
                        .fill(GLASS_RECESSED)
                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(&ep.friendly_name).strong().size(13.0));
                                if ep.is_default {
                                    status_pill(ui, "Default Device", ACCENT_CYAN);
                                }
                                match &ep.status {
                                    EndpointApoStatus::Active(mode) => {
                                        status_pill(
                                            ui,
                                            &format!("Active ({})", mode.cli_key().to_uppercase()),
                                            ACCENT_EMERALD,
                                        );
                                    }
                                    EndpointApoStatus::NeedsRepair(reason) => {
                                        status_pill(ui, "Needs Repair", ACCENT_AMBER);
                                        ui.label(
                                            RichText::new(reason).size(11.0).color(ACCENT_AMBER),
                                        );
                                    }
                                    EndpointApoStatus::NotInstalled => {
                                        status_pill(ui, "Not Installed", TEXT_MUTED);
                                    }
                                }
                                if ep.has_backup {
                                    status_pill(ui, "OEM Backup Safe", ACCENT_EMERALD);
                                }
                            });

                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(format!(
                                    "GUID: {}  •  Current FX: {}",
                                    ep.device_guid, ep.oem_fx_summary
                                ))
                                .size(11.0)
                                .color(TEXT_MUTED),
                            );

                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                let primary_label = match &ep.status {
                                    EndpointApoStatus::NotInstalled => "Install & Enable PrismAPO",
                                    EndpointApoStatus::Active(_) => "Reinstall / Switch Mode",
                                    EndpointApoStatus::NeedsRepair(_) => "Repair PrismAPO",
                                };

                                if ui
                                    .button(RichText::new(primary_label).strong().color(ACCENT_CYAN))
                                    .clicked()
                                {
                                    trigger_install(ep, state, &dll_path, paths);
                                }

                                let can_uninstall = !matches!(
                                    ep.status,
                                    EndpointApoStatus::NotInstalled
                                ) || ep.has_backup;
                                if can_uninstall
                                    && ui
                                        .button(
                                            RichText::new("Uninstall & Restore OEM")
                                                .color(ACCENT_ROSE),
                                        )
                                        .clicked()
                                {
                                    trigger_uninstall(ep, state, paths);
                                }

                                ui.separator();
                                ui.label(
                                    RichText::new("Device Profile:").size(11.5).color(TEXT_MUTED),
                                );
                                let current_binding = app_cfg
                                    .device_profiles
                                    .get(&ep.device_guid)
                                    .cloned()
                                    .unwrap_or_else(|| "Global Active Profile".to_string());
                                egui::ComboBox::from_id_salt(("dev_prof", &ep.device_guid))
                                    .width(190.0)
                                    .selected_text(&current_binding)
                                    .show_ui(ui, |ui| {
                                        if ui
                                            .selectable_label(
                                                !app_cfg.device_profiles.contains_key(&ep.device_guid),
                                                "Global Active Profile",
                                            )
                                            .clicked()
                                        {
                                            app_cfg.device_profiles.remove(&ep.device_guid);
                                            config_changed = true;
                                        }
                                        for prof in &app_cfg.saved_profiles {
                                            let selected = app_cfg
                                                .device_profiles
                                                .get(&ep.device_guid)
                                                .is_some_and(|p| p == &prof.name);
                                            if ui.selectable_label(selected, &prof.name).clicked() {
                                                app_cfg
                                                    .device_profiles
                                                    .insert(ep.device_guid.clone(), prof.name.clone());
                                                config_changed = true;
                                            }
                                        }
                                    });
                            });
                        });
                    ui.add_space(6.0);
                }
            });
    });

    config_changed
}

fn trigger_install(
    ep: &AudioEndpointInfo,
    state: &mut DevicesViewState,
    dll_path: &Option<std::path::PathBuf>,
    paths: &PrismPaths,
) {
    if state.is_elevated {
        let Some(dll) = dll_path else {
            state.status_msg = Some(
                "ERR: prism_apo.dll was not found beside prism-apo.exe. Keep both files together."
                    .into(),
            );
            return;
        };
        match install_prism_apo_on_endpoint(
            &ep.device_guid,
            &ep.friendly_name,
            state.selected_mode,
            dll,
            paths,
        ) {
            Ok(()) => {
                state.status_msg = Some(format!(
                    "OK: Installed PrismAPO ({}) on {} and restarted Windows Audio.",
                    state.selected_mode.label(),
                    ep.friendly_name
                ));
                state.refresh(paths);
            }
            Err(e) => state.status_msg = Some(format!("ERR: {e}")),
        }
    } else {
        let _ = std::fs::remove_file(paths.logs_dir.join("last_elevated_result.txt"));
        let safe_name = ep.friendly_name.replace('"', "'");
        let dll_arg = dll_path
            .as_ref()
            .map(|p| format!(" \"{}\"", p.to_string_lossy()))
            .unwrap_or_default();
        let args = format!(
            "--elevated-install \"{}\" {} \"{}\"{}",
            ep.device_guid,
            state.selected_mode.cli_key(),
            safe_name,
            dll_arg
        );
        match launch_elevated_action(&args) {
            Ok(()) => {
                state.waiting_elevated_poll = Some(Instant::now());
                state.status_msg = Some(format!(
                    "Approve the Windows UAC prompt to install PrismAPO on {}…",
                    ep.friendly_name
                ));
            }
            Err(e) => state.status_msg = Some(format!("ERR: {e}")),
        }
    }
}

fn trigger_uninstall(
    ep: &AudioEndpointInfo,
    state: &mut DevicesViewState,
    paths: &PrismPaths,
) {
    if state.is_elevated {
        match uninstall_prism_apo_from_endpoint(&ep.device_guid, paths) {
            Ok(()) => {
                state.status_msg = Some(format!(
                    "OK: Restored original OEM FxProperties for {} and restarted Windows Audio.",
                    ep.friendly_name
                ));
                state.refresh(paths);
            }
            Err(e) => state.status_msg = Some(format!("ERR: {e}")),
        }
    } else {
        let _ = std::fs::remove_file(paths.logs_dir.join("last_elevated_result.txt"));
        let args = format!("--elevated-uninstall \"{}\"", ep.device_guid);
        match launch_elevated_action(&args) {
            Ok(()) => {
                state.waiting_elevated_poll = Some(Instant::now());
                state.status_msg = Some(format!(
                    "Approve the Windows UAC prompt to restore OEM audio on {}…",
                    ep.friendly_name
                ));
            }
            Err(e) => state.status_msg = Some(format!("ERR: {e}")),
        }
    }
}
