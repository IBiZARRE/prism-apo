use std::collections::HashSet;

use egui::{CornerRadius, RichText, Stroke, Ui};
use prism_core::{PluginRackConfig, PluginSlotConfig};
use prism_plugins::{
    probe_plugin_file, scan_plugin_directories, DiscoveredPlugin, PluginRack, PluginStatus,
};
use uuid::Uuid;

use crate::theme::{
    acrylic_card, status_pill, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_ROSE,
    ACCENT_VIOLET, BORDER_SUBTLE, GLASS_RECESSED, TEXT_MUTED, TEXT_PRIMARY,
};
use crate::widgets::fluent_toggle;

#[derive(Default)]
pub struct PluginsViewState {
    pub discovered: Vec<DiscoveredPlugin>,
    pub search_filter: String,
    pub expanded_params: HashSet<Uuid>,
    pub status_msg: Option<String>,
    pub bridge_active: bool,
}

pub fn show_plugins_view(
    ui: &mut Ui,
    cfg: &mut PluginRackConfig,
    rack: &PluginRack,
    state: &mut PluginsViewState,
) -> bool {
    let mut changed = false;

    acrylic_card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if fluent_toggle(ui, &mut cfg.enabled, ACCENT_CYAN).changed() {
                changed = true;
            }
            ui.label(
                RichText::new("VST2 (REAPLUGS) & VST3 PLUGIN RACK ACTIVE")
                    .strong()
                    .size(13.0)
                    .color(if cfg.enabled { TEXT_PRIMARY } else { TEXT_MUTED }),
            );
            if state.bridge_active {
                status_pill(ui, "APO Audio Bridge Online (Crash-Isolated)", ACCENT_EMERALD);
            } else {
                status_pill(ui, "APO Bridge Standby", ACCENT_AMBER);
            }
        });
        ui.add_space(5.0);
        ui.label(
            RichText::new(
                "Import 64-bit VST2 (.dll, including Cockos ReaPlugs like ReaEQ, ReaComp, ReaFir, ReaGate) or VST3 (.vst3) plugins directly into your real-time Windows audio chain. Plugins run inside PrismAPO's isolated host so a misbehaving VST can never crash Windows Audio (audiodg.exe).",
            )
            .size(12.0)
            .color(TEXT_MUTED),
        );
        ui.add_space(10.0);

        ui.horizontal_wrapped(|ui| {
            if ui
                .button(RichText::new("+ IMPORT VST2 (.DLL) / VST3 FILE").size(11.0).strong())
                .clicked()
            {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("VST2 / VST3 Plugins", &["dll", "vst3"])
                    .pick_file()
                {
                    match probe_plugin_file(&path) {
                        Ok(info) => {
                            let slot = PluginSlotConfig::new(
                                info.name.clone(),
                                info.vendor,
                                info.path,
                                info.format,
                            );
                            cfg.slots.push(slot);
                            cfg.enabled = true;
                            state.status_msg = Some(format!(
                                "Imported {} ({}) into plugin rack.",
                                info.name,
                                info.format.label()
                            ));
                            changed = true;
                        }
                        Err(e) => {
                            state.status_msg = Some(format!("Could not import plugin: {e}"));
                        }
                    }
                }
            }

            if ui
                .button(RichText::new("+ IMPORT .VST3 BUNDLE FOLDER").size(11.0).strong())
                .clicked()
            {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    match probe_plugin_file(&folder) {
                        Ok(info) => {
                            let slot = PluginSlotConfig::new(
                                info.name.clone(),
                                info.vendor,
                                info.path,
                                info.format,
                            );
                            cfg.slots.push(slot);
                            cfg.enabled = true;
                            state.status_msg = Some(format!("Imported VST3 bundle `{}`.", info.name));
                            changed = true;
                        }
                        Err(e) => {
                            state.status_msg = Some(format!("Not a valid VST3 bundle: {e}"));
                        }
                    }
                }
            }

            if ui
                .button(RichText::new("SCAN INSTALLED FOLDERS").size(11.0).strong())
                .clicked()
            {
                state.discovered = scan_plugin_directories(&cfg.search_paths);
                state.status_msg = Some(format!(
                    "Found {} compatible 64-bit VST2/VST3 plugins across {} folders.",
                    state.discovered.len(),
                    cfg.search_paths.len()
                ));
            }

            if ui
                .button(RichText::new("+ ADD SCAN FOLDER").size(11.0).strong())
                .clicked()
            {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    if !cfg.search_paths.contains(&folder) {
                        cfg.search_paths.push(folder);
                        state.discovered = scan_plugin_directories(&cfg.search_paths);
                        changed = true;
                    }
                }
            }
        });

        if let Some(ref msg) = state.status_msg {
            ui.add_space(4.0);
            ui.label(RichText::new(msg).size(11.5).color(ACCENT_CYAN));
        }
    });

    ui.add_space(8.0);

    // Active Plugin Chain Card.
    acrylic_card(ui, |ui| {
        ui.label(
            RichText::new(format!("ACTIVE PLUGIN CHAIN ({})", cfg.slots.len()))
                .size(11.5)
                .strong()
                .color(ACCENT_CYAN),
        );
        ui.add_space(6.0);

        if cfg.slots.is_empty() {
            ui.label(
                RichText::new(
                    "No plugins loaded yet. Click '+ IMPORT VST2 (.DLL) / VST3 FILE' to load ReaEQ / ReaComp / any 64-bit plugin, or scan your VST folders below.",
                )
                .color(TEXT_MUTED),
            );
        } else {
            let len = cfg.slots.len();
            let mut move_up: Option<usize> = None;
            let mut move_down: Option<usize> = None;
            let mut remove_idx: Option<usize> = None;

            for idx in 0..len {
                let slot_id = cfg.slots[idx].id;
                let live_status = rack.slot_status(slot_id);

                egui::Frame::NONE
                    .fill(GLASS_RECESSED)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        let slot = &mut cfg.slots[idx];
                        ui.horizontal_wrapped(|ui| {
                            if fluent_toggle(ui, &mut slot.enabled, ACCENT_CYAN).changed() {
                                changed = true;
                            }
                            ui.label(RichText::new(&slot.name).strong().size(13.0));
                            status_pill(
                                ui,
                                slot.format.label(),
                                match slot.format {
                                    prism_core::PluginFormat::Vst2 => ACCENT_VIOLET,
                                    prism_core::PluginFormat::Vst3 => ACCENT_CYAN,
                                },
                            );

                            match &live_status {
                                Some(PluginStatus::Active) => {
                                    status_pill(ui, "Active", ACCENT_EMERALD);
                                }
                                Some(PluginStatus::Bypassed) => {
                                    status_pill(ui, "Bypassed", TEXT_MUTED);
                                }
                                Some(PluginStatus::Unavailable(msg)) => {
                                    status_pill(ui, "Unavailable", ACCENT_AMBER);
                                    ui.label(RichText::new(msg).size(11.0).color(ACCENT_AMBER));
                                }
                                Some(PluginStatus::Crashed(msg)) => {
                                    status_pill(ui, "Isolated Crash", ACCENT_ROSE);
                                    ui.label(RichText::new(msg).size(11.0).color(ACCENT_ROSE));
                                }
                                None => {
                                    status_pill(ui, "Loading…", TEXT_MUTED);
                                }
                            }

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .button(RichText::new("Remove").color(ACCENT_ROSE))
                                        .clicked()
                                    {
                                        remove_idx = Some(idx);
                                    }
                                    if ui
                                        .add_enabled(idx + 1 < len, egui::Button::new("↓"))
                                        .clicked()
                                    {
                                        move_down = Some(idx);
                                    }
                                    if ui
                                        .add_enabled(idx > 0, egui::Button::new("↑"))
                                        .clicked()
                                    {
                                        move_up = Some(idx);
                                    }
                                },
                            );
                        });

                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .button(RichText::new("Open Plugin UI").strong().color(ACCENT_CYAN))
                                .clicked()
                            {
                                match rack.open_slot_editor(slot_id) {
                                    Ok(()) => {
                                        state.status_msg =
                                            Some(format!("Opened native GUI for {}.", slot.name));
                                    }
                                    Err(e) => {
                                        state.status_msg = Some(format!(
                                            "Editor unavailable for {}: {e}",
                                            slot.name
                                        ));
                                    }
                                }
                            }

                            if ui
                                .button("Save Plugin Preset State")
                                .on_hover_text(
                                    "Captures the plugin's internal FXB/VST3 binary state into your PrismAPO profile.",
                                )
                                .clicked()
                            {
                                if let Some(b64) = rack.capture_slot_state(slot_id) {
                                    slot.state_b64 = Some(b64);
                                    state.status_msg = Some(format!(
                                        "Saved internal preset state for {}.",
                                        slot.name
                                    ));
                                    changed = true;
                                } else {
                                    state.status_msg = Some(format!(
                                        "{} did not return a binary state chunk; parameter values are still saved.",
                                        slot.name
                                    ));
                                }
                            }

                            let is_open = state.expanded_params.contains(&slot_id);
                            if ui
                                .button(if is_open {
                                    "Hide Parameters ▲"
                                } else {
                                    "Parameters ▼"
                                })
                                .clicked()
                            {
                                if is_open {
                                    state.expanded_params.remove(&slot_id);
                                } else {
                                    state.expanded_params.insert(slot_id);
                                }
                            }

                            ui.separator();
                            ui.label("Wet:");
                            let mut wet_pct = slot.wet_mix * 100.0;
                            if ui
                                .add(
                                    egui::Slider::new(&mut wet_pct, 0.0..=100.0)
                                        .suffix("%")
                                        .fixed_decimals(0),
                                )
                                .changed()
                            {
                                slot.wet_mix = wet_pct / 100.0;
                                changed = true;
                            }
                        });

                        ui.label(
                            RichText::new(slot.path.to_string_lossy().as_ref())
                                .size(10.5)
                                .color(TEXT_MUTED),
                        );

                        if state.expanded_params.contains(&slot_id) {
                            ui.add_space(6.0);
                            let params = rack.slot_parameters(slot_id);
                            if params.is_empty() {
                                ui.label(
                                    RichText::new(
                                        "No automatable parameters exposed (use 'Open Plugin UI' on Windows to tweak this plugin).",
                                    )
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                                );
                            } else {
                                egui::ScrollArea::vertical()
                                    .id_salt(("plugin_params", slot_id))
                                    .max_height(180.0)
                                    .show(ui, |ui| {
                                        egui::Grid::new(("param_grid", slot_id))
                                            .num_columns(3)
                                            .spacing([12.0, 4.0])
                                            .show(ui, |ui| {
                                                for p in params {
                                                    ui.label(RichText::new(&p.name).size(11.5));
                                                    let mut val = p.value;
                                                    if ui
                                                        .add(
                                                            egui::Slider::new(&mut val, 0.0..=1.0)
                                                                .show_value(false),
                                                        )
                                                        .changed()
                                                    {
                                                        rack.set_slot_parameter(slot_id, p.id, val);
                                                        slot.params.insert(p.id, val);
                                                        changed = true;
                                                    }
                                                    let disp = if p.display_value.is_empty() {
                                                        format!("{:.2}", val)
                                                    } else {
                                                        p.display_value
                                                    };
                                                    ui.label(
                                                        RichText::new(disp)
                                                            .size(11.0)
                                                            .color(TEXT_MUTED),
                                                    );
                                                    ui.end_row();
                                                }
                                            });
                                    });
                            }
                        }
                    });
                ui.add_space(6.0);
            }

            if let Some(i) = move_up {
                cfg.slots.swap(i - 1, i);
                changed = true;
            }
            if let Some(i) = move_down {
                cfg.slots.swap(i, i + 1);
                changed = true;
            }
            if let Some(i) = remove_idx {
                let removed = cfg.slots.remove(i);
                state.expanded_params.remove(&removed.id);
                changed = true;
            }
        }
    });

    ui.add_space(8.0);

    // Discovered Plugin Browser & Scan Folders Card.
    acrylic_card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("PLUGIN BROWSER ({} FOUND)", state.discovered.len()))
                    .size(11.5)
                    .strong()
                    .color(ACCENT_CYAN),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.search_filter)
                        .hint_text("Filter (e.g. ReaEQ, ReaComp)…")
                        .desired_width(220.0),
                );
            });
        });
        ui.add_space(6.0);

        if state.discovered.is_empty() {
            ui.label(
                RichText::new(
                    "Click 'SCAN INSTALLED FOLDERS' to discover ReaPlugs, VST2, and VST3 plugins.",
                )
                .size(11.5)
                .color(TEXT_MUTED),
            );
        } else {
            let needle = state.search_filter.to_ascii_lowercase();
            egui::ScrollArea::vertical()
                .id_salt("discovered_plugins_scroll")
                .max_height(180.0)
                .show(ui, |ui| {
                    for plugin in &state.discovered {
                        if !needle.is_empty()
                            && !plugin.name.to_ascii_lowercase().contains(&needle)
                            && !plugin.vendor.to_ascii_lowercase().contains(&needle)
                        {
                            continue;
                        }
                        ui.horizontal(|ui| {
                            if ui.button("+ Add").clicked() {
                                cfg.slots.push(PluginSlotConfig::new(
                                    plugin.name.clone(),
                                    plugin.vendor.clone(),
                                    plugin.path.clone(),
                                    plugin.format,
                                ));
                                cfg.enabled = true;
                                state.status_msg = Some(format!("Added `{}` to rack.", plugin.name));
                                changed = true;
                            }
                            ui.label(RichText::new(&plugin.name).strong());
                            status_pill(ui, plugin.format.label(), ACCENT_CYAN);
                            ui.label(RichText::new(&plugin.vendor).size(11.5).color(TEXT_MUTED));
                        });
                    }
                });
        }

        ui.add_space(6.0);
        ui.collapsing(
            RichText::new(format!("Watched Scan Folders ({})", cfg.search_paths.len()))
                .size(11.5)
                .color(TEXT_MUTED),
            |ui| {
                let mut remove_path: Option<usize> = None;
                for (i, path) in cfg.search_paths.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.small_button("✕").clicked() {
                            remove_path = Some(i);
                        }
                        ui.label(
                            RichText::new(path.to_string_lossy().as_ref())
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                    });
                }
                if let Some(i) = remove_path {
                    cfg.search_paths.remove(i);
                    changed = true;
                }
            },
        );
    });

    changed
}
