use prism_core::PluginFormat;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PluginError {
    #[error("Plugin file not found: {0}")]
    NotFound(PathBuf),
    #[error("Unsupported plugin format or architecture: {0}")]
    Unsupported(String),
    #[error("Failed to load dynamic library: {0}")]
    LibraryLoad(String),
    #[error("Plugin initialization failed: {0}")]
    InitFailed(String),
    #[error("Plugin editor unavailable: {0}")]
    EditorUnavailable(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredPlugin {
    pub name: String,
    pub vendor: String,
    pub path: PathBuf,
    pub format: PluginFormat,
    pub num_inputs: usize,
    pub num_outputs: usize,
}

#[derive(Debug, Clone)]
pub struct PluginParamInfo {
    pub id: u32,
    pub name: String,
    pub display_value: String,
    pub value: f32,
    pub default_value: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginStatus {
    Active,
    Bypassed,
    Crashed(String),
    Unavailable(String),
}
