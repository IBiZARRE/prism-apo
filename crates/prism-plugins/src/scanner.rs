use prism_core::PluginFormat;
use std::fs;
use std::path::{Path, PathBuf};

use crate::types::{DiscoveredPlugin, PluginError};

/// Scan directories recursively (bounded depth) for 64-bit VST2 (`.dll`, including ReaPlugs)
/// and VST3 (`.vst3` bundle directories or single `.vst3` binaries).
pub fn scan_plugin_directories(dirs: &[PathBuf]) -> Vec<DiscoveredPlugin> {
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for root in dirs {
        if !root.exists() {
            continue;
        }
        walk_dir(root, 0, &mut found, &mut seen);
    }

    found.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    found
}

fn walk_dir(
    dir: &Path,
    depth: usize,
    found: &mut Vec<DiscoveredPlugin>,
    seen: &mut std::collections::HashSet<PathBuf>,
) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase());

        if ext.as_deref() == Some("vst3") {
            if seen.insert(path.clone()) {
                if let Ok(info) = probe_plugin_file(&path) {
                    found.push(info);
                }
            }
            continue;
        }

        if path.is_dir() {
            walk_dir(&path, depth + 1, found, seen);
        } else if ext.as_deref() == Some("dll") && seen.insert(path.clone()) {
            if let Ok(info) = probe_plugin_file(&path) {
                found.push(info);
            }
        }
    }
}

/// Resolve the actual binary inside a `.vst3` bundle directory on Windows/Linux/macOS,
/// or return the file directly if it's a flat `.vst3` or `.dll` binary.
pub fn resolve_vst3_binary(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    if path.is_dir() {
        #[cfg(target_os = "windows")]
        let arch_dir = path.join("Contents").join("x86_64-win");
        #[cfg(target_os = "linux")]
        let arch_dir = path.join("Contents").join("x86_64-linux");
        #[cfg(target_os = "macos")]
        let arch_dir = path.join("Contents").join("MacOS");

        if let Ok(entries) = fs::read_dir(&arch_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// Inspect a single plugin file/bundle without risking a crash during scanning.
/// Checks PE64 architecture header on `.dll` files to reject 32-bit x86 DLLs cleanly.
pub fn probe_plugin_file(path: &Path) -> Result<DiscoveredPlugin, PluginError> {
    if !path.exists() {
        return Err(PluginError::NotFound(path.to_path_buf()));
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown Plugin")
        .to_string();

    match ext.as_str() {
        "vst3" => {
            let bin = resolve_vst3_binary(path).ok_or_else(|| {
                PluginError::Unsupported("VST3 bundle missing binary for this architecture".into())
            })?;
            #[cfg(windows)]
            if !is_pe64_file(&bin) {
                return Err(PluginError::Unsupported(format!(
                    "{} is not a 64-bit x64 VST3 binary",
                    stem
                )));
            }
            let _ = bin;
            let vendor = infer_vendor_from_path(path, &stem);
            Ok(DiscoveredPlugin {
                name: prettify_plugin_name(&stem),
                vendor,
                path: path.to_path_buf(),
                format: PluginFormat::Vst3,
                num_inputs: 2,
                num_outputs: 2,
            })
        }
        "dll" => {
            // Verify PE64 header so 32-bit VST2 DLLs or non-PE files are skipped gracefully.
            if !is_pe64_file(path) {
                return Err(PluginError::Unsupported(format!(
                    "{} is not a 64-bit Windows DLL",
                    stem
                )));
            }
            let vendor = infer_vendor_from_path(path, &stem);
            Ok(DiscoveredPlugin {
                name: prettify_plugin_name(&stem),
                vendor,
                path: path.to_path_buf(),
                format: PluginFormat::Vst2,
                num_inputs: 2,
                num_outputs: 2,
            })
        }
        _ => Err(PluginError::Unsupported(format!(
            "Unsupported extension `.{ext}` (expected `.dll` or `.vst3`)"
        ))),
    }
}

/// Fast PE header check: verifies MZ signature, PE\0\0 header, and AMD64 machine type (0x8664).
pub fn is_pe64_file(path: &Path) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    if bytes.len() < 0x44 || &bytes[0..2] != b"MZ" {
        return false;
    }
    let pe_offset = u32::from_le_bytes([bytes[0x3C], bytes[0x3D], bytes[0x3E], bytes[0x3F]]) as usize;
    if pe_offset + 6 > bytes.len() {
        return false;
    }
    if &bytes[pe_offset..pe_offset + 4] != b"PE\0\0" {
        return false;
    }
    let machine = u16::from_le_bytes([bytes[pe_offset + 4], bytes[pe_offset + 5]]);
    machine == 0x8664 // IMAGE_FILE_MACHINE_AMD64
}

fn infer_vendor_from_path(path: &Path, stem: &str) -> String {
    let lower = stem.to_ascii_lowercase();
    if lower.starts_with("rea") {
        return "Cockos (ReaPlugs)".to_string();
    }
    if let Some(parent) = path.parent().and_then(|p| p.file_name()).and_then(|s| s.to_str()) {
        let p_low = parent.to_ascii_lowercase();
        if p_low.contains("reaplug") {
            return "Cockos (ReaPlugs)".to_string();
        }
        if !matches!(p_low.as_str(), "vstplugins" | "vst3" | "vst2" | "plugins") {
            return parent.to_string();
        }
    }
    "Third-Party".to_string()
}

fn prettify_plugin_name(stem: &str) -> String {
    let cleaned = stem
        .trim_end_matches("-standalone")
        .trim_end_matches("_standalone")
        .trim_end_matches("-x64")
        .trim_end_matches("_x64");
    match cleaned.to_ascii_lowercase().as_str() {
        "reaeq" => "ReaEQ (Cockos)".to_string(),
        "reacomp" => "ReaComp (Cockos)".to_string(),
        "reafir" => "ReaFir (Cockos)".to_string(),
        "reagate" => "ReaGate (Cockos)".to_string(),
        "reaxcomp" => "ReaXcomp (Cockos)".to_string(),
        "readelay" => "ReaDelay (Cockos)".to_string(),
        "reajs" => "ReaJS (Cockos)".to_string(),
        "reastream" => "ReaStream (Cockos)".to_string(),
        _ => cleaned.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prettifies_reaplugs_names() {
        assert_eq!(prettify_plugin_name("reaeq-standalone"), "ReaEQ (Cockos)");
        assert_eq!(prettify_plugin_name("reafir_standalone"), "ReaFir (Cockos)");
    }
}
