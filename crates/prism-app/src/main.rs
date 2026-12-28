#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod audition;
mod theme;
mod ui;
mod widgets;
mod win_backdrop;

use std::path::PathBuf;
use std::process::ExitCode;

use prism_apo::{
    install_prism_apo_on_endpoint, locate_source_apo_dll, restart_windows_audio_service,
    uninstall_prism_apo_from_endpoint, ApoInstallMode,
};
use prism_core::PrismPaths;

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    // Handle UAC-elevated one-shot installer actions invoked via `ShellExecuteW("runas", ...)`.
    let args: Vec<String> = std::env::args().collect();
    if let Some(code) = try_handle_elevated_cli(&args) {
        return code;
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("PrismAPO — Windows Audio DSP Studio")
            .with_inner_size([1340.0, 840.0])
            .with_min_inner_size([1080.0, 680.0])
            .with_decorations(false)
            .with_transparent(true),
        ..Default::default()
    };

    match eframe::run_native(
        "PrismAPO",
        options,
        Box::new(|cc| {
            theme::apply_studio_theme(&cc.egui_ctx);
            Ok(Box::new(app::PrismStudioApp::new(cc)))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!("Failed to launch PrismAPO GUI: {err}");
            ExitCode::FAILURE
        }
    }
}

fn write_elevated_status(paths: &PrismPaths, msg: &str) {
    let _ = paths.ensure_dirs();
    let _ = std::fs::write(paths.logs_dir.join("last_elevated_result.txt"), msg);
}

fn try_handle_elevated_cli(args: &[String]) -> Option<ExitCode> {
    let cmd = args.get(1)?.as_str();
    let paths = PrismPaths::discover();

    match cmd {
        "--elevated-install" => {
            let guid = args.get(2).cloned().unwrap_or_default();
            let mode = args
                .get(3)
                .map(|m| ApoInstallMode::from_cli_key(m))
                .unwrap_or(ApoInstallMode::SfxEfx);
            let friendly = args
                .get(4)
                .cloned()
                .unwrap_or_else(|| "Windows Audio Device".to_string());
            let dll = args
                .get(5)
                .map(PathBuf::from)
                .or_else(|| locate_source_apo_dll(&paths));

            let res = match dll {
                Some(path) => install_prism_apo_on_endpoint(&guid, &friendly, mode, &path, &paths),
                None => Err(prism_apo::InstallerError::DllNotFound(
                    "prism_apo.dll not found next to prism-apo.exe".into(),
                )),
            };
            match res {
                Ok(()) => {
                    write_elevated_status(
                        &paths,
                        &format!(
                            "OK: Installed PrismAPO ({}) on {friendly} and restarted Windows Audio.",
                            mode.label()
                        ),
                    );
                    Some(ExitCode::SUCCESS)
                }
                Err(e) => {
                    write_elevated_status(&paths, &format!("ERR: {e}"));
                    Some(ExitCode::FAILURE)
                }
            }
        }
        "--elevated-uninstall" => {
            let guid = args.get(2).cloned().unwrap_or_default();
            match uninstall_prism_apo_from_endpoint(&guid, &paths) {
                Ok(()) => {
                    write_elevated_status(
                        &paths,
                        &format!(
                            "OK: Restored original OEM audio configuration for {guid} and restarted Windows Audio."
                        ),
                    );
                    Some(ExitCode::SUCCESS)
                }
                Err(e) => {
                    write_elevated_status(&paths, &format!("ERR: {e}"));
                    Some(ExitCode::FAILURE)
                }
            }
        }
        "--elevated-restart-audio" => match restart_windows_audio_service() {
            Ok(()) => {
                write_elevated_status(&paths, "OK: Restarted Windows Audio service (Audiosrv).");
                Some(ExitCode::SUCCESS)
            }
            Err(e) => {
                write_elevated_status(&paths, &format!("ERR: {e}"));
                Some(ExitCode::FAILURE)
            }
        },
        _ => None,
    }
}
