use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Standard filesystem locations shared between `prism-apo.exe` (user session)
/// and `prism_apo.dll` (running inside `audiodg.exe` as `NT AUTHORITY\LOCAL SERVICE`).
///
/// On Windows this resolves to `C:\ProgramData\PrismAPO` so the audio service
/// always has read access even if the user launches the portable `.exe` from `Downloads`.
#[derive(Debug, Clone)]
pub struct PrismPaths {
    pub root: PathBuf,
    pub presets_dir: PathBuf,
    pub ir_dir: PathBuf,
    pub backups_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub active_config_file: PathBuf,
    pub staged_apo_dll: PathBuf,
}

impl PrismPaths {
    pub fn discover() -> Self {
        let root = Self::default_root();
        Self::from_root(root)
    }

    pub fn from_root(root: PathBuf) -> Self {
        Self {
            presets_dir: root.join("presets"),
            ir_dir: root.join("ir"),
            backups_dir: root.join("backups"),
            logs_dir: root.join("logs"),
            active_config_file: root.join("active_config.json"),
            staged_apo_dll: root.join("prism_apo.dll"),
            root,
        }
    }

    fn default_root() -> PathBuf {
        #[cfg(windows)]
        {
            if let Ok(program_data) = std::env::var("ProgramData") {
                return PathBuf::from(program_data).join("PrismAPO");
            }
            PathBuf::from(r"C:\ProgramData\PrismAPO")
        }

        #[cfg(not(windows))]
        {
            if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
                return PathBuf::from(xdg).join("prism-apo");
            }
            if let Ok(home) = std::env::var("HOME") {
                return PathBuf::from(home).join(".config").join("prism-apo");
            }
            PathBuf::from("/tmp/prism-apo")
        }
    }

    /// Ensure all required directories exist.
    pub fn ensure_dirs(&self) -> io::Result<()> {
        fs::create_dir_all(&self.root)?;
        fs::create_dir_all(&self.presets_dir)?;
        fs::create_dir_all(&self.ir_dir)?;
        fs::create_dir_all(&self.backups_dir)?;
        fs::create_dir_all(&self.logs_dir)?;
        Ok(())
    }

    /// Copy an external file (such as an IR `.wav` from `Downloads`) into `C:\ProgramData\PrismAPO\ir`
    /// so `audiodg.exe` (`LocalService`) can always read it without user-folder ACL errors.
    pub fn stage_ir_file(&self, source: &Path) -> io::Result<PathBuf> {
        self.ensure_dirs()?;
        let file_name = source
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "IR path has no filename"))?;
        let dest = self.ir_dir.join(file_name);
        if source != dest {
            fs::copy(source, &dest)?;
        }
        Ok(dest)
    }

    /// Atomically write bytes to a file (write to `.tmp` then rename) so `audiodg.exe`
    /// never observes a truncated JSON file during live config hot-reload.
    pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, bytes)?;
        #[cfg(windows)]
        {
            // On Windows, `fs::rename` fails if the destination exists in some older layers;
            // remove-or-replace safely after write succeeds.
            if path.exists() {
                let _ = fs::remove_file(path);
            }
        }
        fs::rename(&tmp, path)?;
        Ok(())
    }
}
