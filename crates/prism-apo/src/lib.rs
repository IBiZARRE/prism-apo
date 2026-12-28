//! PrismAPO Windows Audio Processing Object (`prism_apo.dll`) & MMDevice installer library.

pub mod guids;
pub mod installer;

#[cfg(windows)]
pub mod apo_com;

pub use installer::{
    enumerate_render_endpoints, install_prism_apo_on_endpoint, is_process_elevated,
    launch_elevated_action, locate_source_apo_dll, register_com_server,
    restart_windows_audio_service, stage_apo_dll, uninstall_prism_apo_from_endpoint,
    unregister_com_server, ApoInstallMode, AudioEndpointInfo, EndpointApoStatus, FxBackup,
    InstallerError,
};
