//! Safe Windows MMDevice APO installer, backup/restore manager, ACL stager,
//! and `Audiosrv` service controller.

use std::path::{Path, PathBuf};

use prism_core::PrismPaths;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// APO mounting architecture for a Windows render endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApoInstallMode {
    /// Modern Windows 10/11 Endpoint Effect (`EFX`) — recommended for most DACs, headphones & 7.1 AVRs.
    SfxEfx,
    /// Modern Windows 10/11 Mode Effect (`MFX`) — alternative for Realtek/Dolby UAD drivers.
    SfxMfx,
    /// Legacy Post-Mix (`GFX`) — fallback for older USB DAC drivers that ignore SFX/EFX.
    LfxGfx,
}

impl ApoInstallMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::SfxEfx => "SFX/EFX (Recommended — Win 10/11)",
            Self::SfxMfx => "SFX/MFX (Alternative UAD Drivers)",
            Self::LfxGfx => "LFX/GFX (Legacy Compatibility)",
        }
    }

    pub fn cli_key(self) -> &'static str {
        match self {
            Self::SfxEfx => "sfx_efx",
            Self::SfxMfx => "sfx_mfx",
            Self::LfxGfx => "lfx_gfx",
        }
    }

    pub fn from_cli_key(s: &str) -> Self {
        match s {
            "sfx_mfx" => Self::SfxMfx,
            "lfx_gfx" => Self::LfxGfx,
            _ => Self::SfxEfx,
        }
    }
}

/// Live registration health of PrismAPO on a Windows audio render endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndpointApoStatus {
    NotInstalled,
    Active(ApoInstallMode),
    NeedsRepair(String),
}

/// Summary of an active Windows audio render endpoint (`MMDevices\Audio\Render\{guid}`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioEndpointInfo {
    /// Full WASAPI endpoint ID, e.g. `{0.0.0.00000000}.{12345678-...}`.
    pub endpoint_id: String,
    /// Registry subkey GUID `{12345678-...}`.
    pub device_guid: String,
    pub friendly_name: String,
    pub is_default: bool,
    pub status: EndpointApoStatus,
    pub has_backup: bool,
    pub oem_fx_summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupRegValue {
    pub name: String,
    /// Windows REG_* numeric type (1=SZ, 2=EXPAND_SZ, 3=BINARY, 4=DWORD, 7=MULTI_SZ).
    pub reg_type: u32,
    /// Base64-encoded exact raw registry bytes for lossless restoration.
    pub data_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FxBackup {
    pub device_guid: String,
    pub friendly_name: String,
    pub values: Vec<BackupRegValue>,
}

#[derive(Debug, Error)]
pub enum InstallerError {
    #[error("Administrator privileges are required to modify Windows audio APO registration")]
    ElevationRequired,
    #[error("Source APO DLL not found at {0}")]
    DllNotFound(String),
    #[error("Windows API error during {context}: {detail}")]
    WinApi { context: String, detail: String },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Backup serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Locate `prism_apo.dll` next to the running executable or in `C:\ProgramData\PrismAPO`.
pub fn locate_source_apo_dll(paths: &PrismPaths) -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let beside = dir.join("prism_apo.dll");
            if beside.exists() {
                return Some(beside);
            }
            // During `cargo run` development inside `target/debug` or `target/release`.
            let deps_candidate = dir.join("deps").join("prism_apo.dll");
            if deps_candidate.exists() {
                return Some(deps_candidate);
            }
        }
    }
    if paths.staged_apo_dll.exists() {
        return Some(paths.staged_apo_dll.clone());
    }
    None
}

pub fn backup_file_for_guid(paths: &PrismPaths, device_guid: &str) -> PathBuf {
    let clean: String = device_guid
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '{' || *c == '}')
        .collect();
    paths.backups_dir.join(format!("{clean}.json"))
}

// ============================================================================
// Windows Native Implementation
// ============================================================================
#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::c_void;
    use std::thread;
    use std::time::{Duration, Instant};

    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Foundation::{
        CloseHandle, LocalFree, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, HANDLE, HLOCAL, LUID,
        WIN32_ERROR,
    };
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW,
        SDDL_REVISION_1, SE_FILE_OBJECT, SE_REGISTRY_KEY,
    };
    use windows::Win32::Security::{
        AdjustTokenPrivileges, CreateWellKnownSid, GetSecurityDescriptorDacl, GetTokenInformation,
        LookupPrivilegeValueW, TokenElevation, WinBuiltinAdministratorsSid, ACL,
        DACL_SECURITY_INFORMATION, LUID_AND_ATTRIBUTES, OWNER_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
        STGM_READ,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegEnumValueW,
        RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS,
        KEY_READ, KEY_WRITE, REG_BINARY, REG_DWORD, REG_MULTI_SZ, REG_OPTION_NON_VOLATILE,
        REG_SZ, REG_VALUE_TYPE,
    };
    use windows::Win32::System::Services::{
        CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, QueryServiceStatus,
        StartServiceW, SC_MANAGER_CONNECT, SERVICE_CONTROL_STOP, SERVICE_QUERY_STATUS,
        SERVICE_RUNNING, SERVICE_START, SERVICE_STATUS, SERVICE_STOP, SERVICE_STOPPED,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    use crate::guids::*;

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn to_multi_sz(items: &[&str]) -> Vec<u8> {
        let mut wide: Vec<u16> = Vec::new();
        for item in items {
            wide.extend(item.encode_utf16());
            wide.push(0);
        }
        wide.push(0);
        let mut bytes = Vec::with_capacity(wide.len() * 2);
        for w in wide {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        bytes
    }

    fn wide_str_to_bytes(s: &str) -> Vec<u8> {
        let w = to_wide(s);
        let mut bytes = Vec::with_capacity(w.len() * 2);
        for u in w {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        bytes
    }

    fn win_err(context: &str, err: impl std::fmt::Display) -> InstallerError {
        InstallerError::WinApi {
            context: context.to_string(),
            detail: err.to_string(),
        }
    }

    fn check_win32(context: &str, code: WIN32_ERROR) -> Result<(), InstallerError> {
        if code == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(InstallerError::WinApi {
                context: context.to_string(),
                detail: format!("Win32 error {}", code.0),
            })
        }
    }

    pub fn is_process_elevated() -> bool {
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut elevation = TOKEN_ELEVATION::default();
            let mut ret_len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elevation as *mut _ as *mut c_void),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret_len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && elevation.TokenIsElevated != 0
        }
    }

    pub fn launch_elevated_action(args: &str) -> Result<(), InstallerError> {
        let exe = std::env::current_exe()?;
        let verb = to_wide("runas");
        let file = to_wide(&exe.to_string_lossy());
        let params = to_wide(args);
        let hinst = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(file.as_ptr()),
                PCWSTR(params.as_ptr()),
                PCWSTR::null(),
                SW_HIDE,
            )
        };
        if (hinst.0 as isize) <= 32 {
            return Err(win_err(
                "UAC Elevation (ShellExecuteW)",
                format!("return code {}", hinst.0 as isize),
            ));
        }
        Ok(())
    }

    fn enable_privilege(name: &str) -> Result<(), InstallerError> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &mut token,
            )
            .map_err(|e| win_err("OpenProcessToken", e))?;

            let wide_name = to_wide(name);
            let mut luid = LUID::default();
            let lookup = LookupPrivilegeValueW(None, PCWSTR(wide_name.as_ptr()), &mut luid);
            if let Err(e) = lookup {
                let _ = CloseHandle(token);
                return Err(win_err("LookupPrivilegeValueW", e));
            }

            let tp = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            let res = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
            let _ = CloseHandle(token);
            res.map_err(|e| win_err("AdjustTokenPrivileges", e))
        }
    }

    fn enable_admin_privileges() {
        let _ = enable_privilege("SeTakeOwnershipPrivilege");
        let _ = enable_privilege("SeRestorePrivilege");
        let _ = enable_privilege("SeBackupPrivilege");
    }

    /// Take ownership of a TrustedInstaller-owned HKLM registry key and grant
    /// Full Control to SYSTEM + Administrators while preserving Read for LOCAL SERVICE & Users.
    fn take_registry_ownership(hklm_subkey: &str) -> Result<(), InstallerError> {
        enable_admin_privileges();
        let object_name = to_wide(&format!("MACHINE\\{hklm_subkey}"));

        unsafe {
            // Build Administrators SID for ownership transfer.
            let mut sid_buf = vec![0u8; 68];
            let mut sid_size = sid_buf.len() as u32;
            let admin_sid = PSID(sid_buf.as_mut_ptr() as *mut c_void);
            CreateWellKnownSid(WinBuiltinAdministratorsSid, None, Some(admin_sid), &mut sid_size)
                .map_err(|e| win_err("CreateWellKnownSid", e))?;

            let err1 = SetNamedSecurityInfoW(
                PCWSTR(object_name.as_ptr()),
                SE_REGISTRY_KEY,
                OWNER_SECURITY_INFORMATION,
                Some(admin_sid),
                None,
                None,
                None,
            );
            check_win32("SetNamedSecurityInfoW (Owner)", err1)?;

            // Grant SYSTEM & Administrators Full Control; LOCAL SERVICE & Built-in Users Read.
            let sddl = to_wide("D:(A;CI;KA;;;SY)(A;CI;KA;;;BA)(A;CI;KR;;;LS)(A;CI;KR;;;BU)");
            let mut sd = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .map_err(|e| win_err("ConvertStringSecurityDescriptorToSecurityDescriptorW", e))?;

            let mut dacl_present = windows_core::BOOL(0);
            let mut dacl_defaulted = windows_core::BOOL(0);
            let mut dacl: *mut ACL = std::ptr::null_mut();
            let got = GetSecurityDescriptorDacl(sd, &mut dacl_present, &mut dacl, &mut dacl_defaulted);
            if let Err(e) = got {
                let _ = LocalFree(Some(HLOCAL(sd.0)));
                return Err(win_err("GetSecurityDescriptorDacl", e));
            }

            let err2 = SetNamedSecurityInfoW(
                PCWSTR(object_name.as_ptr()),
                SE_REGISTRY_KEY,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(dacl),
                None,
            );
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            check_win32("SetNamedSecurityInfoW (DACL)", err2)
        }
    }

    /// Ensure `NT AUTHORITY\LOCAL SERVICE` (`audiodg.exe`) and `Authenticated Users`
    /// have Read+Execute permissions on `C:\ProgramData\PrismAPO` and `prism_apo.dll`.
    fn apply_local_service_file_acl(path: &Path) -> Result<(), InstallerError> {
        let object_name = to_wide(&path.to_string_lossy());
        let sddl = to_wide("D:(A;OICI;GA;;;SY)(A;OICI;GA;;;BA)(A;OICI;GRGX;;;LS)(A;OICI;GRGX;;;AU)");
        unsafe {
            let mut sd = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .map_err(|e| win_err("SDDL file ACL", e))?;

            let mut dacl_present = windows_core::BOOL(0);
            let mut dacl_defaulted = windows_core::BOOL(0);
            let mut dacl: *mut ACL = std::ptr::null_mut();
            let got = GetSecurityDescriptorDacl(sd, &mut dacl_present, &mut dacl, &mut dacl_defaulted);
            if let Err(e) = got {
                let _ = LocalFree(Some(HLOCAL(sd.0)));
                return Err(win_err("GetSecurityDescriptorDacl (file)", e));
            }

            let err = SetNamedSecurityInfoW(
                PCWSTR(object_name.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(dacl),
                None,
            );
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            check_win32("SetNamedSecurityInfoW (file ACL)", err)
        }
    }

    pub fn stage_apo_dll(source_dll: &Path, paths: &PrismPaths) -> Result<PathBuf, InstallerError> {
        if !source_dll.exists() {
            return Err(InstallerError::DllNotFound(
                source_dll.to_string_lossy().into_owned(),
            ));
        }
        paths.ensure_dirs()?;
        let dest = &paths.staged_apo_dll;
        if source_dll != dest {
            // If `audiodg.exe` currently holds a file lock on `prism_apo.dll`, Windows permits
            // renaming the locked DLL out of the way before copying the new version in place!
            if dest.exists() {
                let old = paths.root.join("prism_apo.dll.old");
                let _ = std::fs::remove_file(&old);
                if std::fs::copy(source_dll, dest).is_err() {
                    let _ = std::fs::rename(dest, &old);
                    std::fs::copy(source_dll, dest)?;
                }
            } else {
                std::fs::copy(source_dll, dest)?;
            }
        }
        let _ = apply_local_service_file_acl(&paths.root);
        let _ = apply_local_service_file_acl(dest);
        Ok(dest.clone())
    }

    fn reg_create_key(subkey: &str) -> Result<HKEY, InstallerError> {
        let w = to_wide(subkey);
        let mut hkey = HKEY::default();
        let err = unsafe {
            RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(w.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_ALL_ACCESS,
                None,
                &mut hkey,
                None,
            )
        };
        check_win32(&format!("RegCreateKeyExW({subkey})"), err)?;
        Ok(hkey)
    }

    fn reg_set_sz(hkey: HKEY, name: Option<&str>, value: &str) -> Result<(), InstallerError> {
        let wname = name.map(to_wide);
        let ptr = wname
            .as_ref()
            .map(|v| PCWSTR(v.as_ptr()))
            .unwrap_or(PCWSTR::null());
        let bytes = wide_str_to_bytes(value);
        let err = unsafe { RegSetValueExW(hkey, ptr, None, REG_SZ, Some(&bytes)) };
        check_win32("RegSetValueExW(REG_SZ)", err)
    }

    fn reg_set_dword(hkey: HKEY, name: &str, value: u32) -> Result<(), InstallerError> {
        let wname = to_wide(name);
        let bytes = value.to_le_bytes();
        let err = unsafe {
            RegSetValueExW(
                hkey,
                PCWSTR(wname.as_ptr()),
                None,
                REG_DWORD,
                Some(&bytes),
            )
        };
        check_win32("RegSetValueExW(REG_DWORD)", err)
    }

    fn reg_set_multi_sz(hkey: HKEY, name: &str, values: &[&str]) -> Result<(), InstallerError> {
        let wname = to_wide(name);
        let bytes = to_multi_sz(values);
        let err = unsafe {
            RegSetValueExW(
                hkey,
                PCWSTR(wname.as_ptr()),
                None,
                REG_MULTI_SZ,
                Some(&bytes),
            )
        };
        check_win32("RegSetValueExW(REG_MULTI_SZ)", err)
    }

    fn reg_delete_value_ignore_missing(hkey: HKEY, name: &str) {
        let wname = to_wide(name);
        let _ = unsafe { RegDeleteValueW(hkey, PCWSTR(wname.as_ptr())) };
    }

    fn reg_query_sz(hkey: HKEY, name: &str) -> Option<String> {
        let wname = to_wide(name);
        let mut reg_type = REG_VALUE_TYPE(0);
        let mut size = 0u32;
        let err = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(wname.as_ptr()),
                None,
                Some(&mut reg_type),
                None,
                Some(&mut size),
            )
        };
        if err != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        let err = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(wname.as_ptr()),
                None,
                Some(&mut reg_type),
                Some(buf.as_mut_ptr()),
                Some(&mut size),
            )
        };
        if err != ERROR_SUCCESS {
            return None;
        }
        let wide: Vec<u16> = buf
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
        Some(String::from_utf16_lossy(&wide[..end]))
    }

    fn reg_query_dword(hkey: HKEY, name: &str) -> Option<u32> {
        let wname = to_wide(name);
        let mut reg_type = REG_VALUE_TYPE(0);
        let mut val = [0u8; 4];
        let mut size = 4u32;
        let err = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(wname.as_ptr()),
                None,
                Some(&mut reg_type),
                Some(val.as_mut_ptr()),
                Some(&mut size),
            )
        };
        if err == ERROR_SUCCESS && reg_type == REG_DWORD && size == 4 {
            Some(u32::from_le_bytes(val))
        } else {
            None
        }
    }

    pub fn register_com_server(dll_path: &Path) -> Result<(), InstallerError> {
        // 1. Register COM InprocServer32.
        let clsid_key_path = format!(r"SOFTWARE\Classes\CLSID\{PRISM_APO_CLSID_STR}");
        let clsid_key = reg_create_key(&clsid_key_path)?;
        let _ = reg_set_sz(clsid_key, None, "PrismAPO High-Fidelity DSP");
        unsafe {
            let _ = RegCloseKey(clsid_key);
        }

        let inproc_path = format!(r"{clsid_key_path}\InprocServer32");
        let inproc_key = reg_create_key(&inproc_path)?;
        let dll_str = dll_path.to_string_lossy();
        let res1 = reg_set_sz(inproc_key, None, &dll_str);
        let res2 = reg_set_sz(inproc_key, Some("ThreadingModel"), "Both");
        unsafe {
            let _ = RegCloseKey(inproc_key);
        }
        res1?;
        res2?;

        // 2. Register under AudioEngine\AudioProcessingObjects.
        let apo_path =
            format!(r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{PRISM_APO_CLSID_STR}");
        let apo_key = reg_create_key(&apo_path)?;
        let write_result = (|| -> Result<(), InstallerError> {
            reg_set_sz(apo_key, Some("FriendlyName"), "PrismAPO High-Fidelity DSP")?;
            reg_set_sz(
                apo_key,
                Some("Copyright"),
                "Copyright (c) PrismAPO Contributors (MIT)",
            )?;
            reg_set_dword(apo_key, "MajorVersion", 1)?;
            reg_set_dword(apo_key, "MinorVersion", 0)?;
            // APO_FLAG_INPLACE (1) | SAMPLESPERFRAME (2) | FRAMESPERSECOND (4) | BITSPERSAMPLE (8) = 15
            reg_set_dword(apo_key, "Flags", 0x0000_000F)?;
            reg_set_dword(apo_key, "MinInputConnections", 1)?;
            reg_set_dword(apo_key, "MaxInputConnections", 1)?;
            reg_set_dword(apo_key, "MinOutputConnections", 1)?;
            reg_set_dword(apo_key, "MaxOutputConnections", 1)?;
            reg_set_dword(apo_key, "MaxInstances", u32::MAX)?;
            reg_set_dword(apo_key, "NumAPOInterfaces", APO_INTERFACE_IIDS.len() as u32)?;
            for (idx, iid) in APO_INTERFACE_IIDS.iter().enumerate() {
                reg_set_sz(apo_key, Some(&format!("APOInterface{idx}")), iid)?;
            }
            Ok(())
        })();
        unsafe {
            let _ = RegCloseKey(apo_key);
        }
        write_result
    }

    pub fn unregister_com_server() -> Result<(), InstallerError> {
        let clsid_key_path = to_wide(&format!(r"SOFTWARE\Classes\CLSID\{PRISM_APO_CLSID_STR}"));
        let apo_path = to_wide(&format!(
            r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{PRISM_APO_CLSID_STR}"
        ));
        unsafe {
            let _ = RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(clsid_key_path.as_ptr()));
            let _ = RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(apo_path.as_ptr()));
        }
        Ok(())
    }

    fn read_all_reg_values(hkey: HKEY) -> Vec<BackupRegValue> {
        let mut out = Vec::new();
        let mut idx = 0u32;
        loop {
            let mut name_buf = vec![0u16; 512];
            let mut name_len = name_buf.len() as u32;
            let mut reg_type = 0u32;
            let mut data_len = 0u32;

            let err = unsafe {
                RegEnumValueW(
                    hkey,
                    idx,
                    Some(PWSTR(name_buf.as_mut_ptr())),
                    &mut name_len,
                    None,
                    Some(&mut reg_type),
                    None,
                    Some(&mut data_len),
                )
            };
            if err == ERROR_NO_MORE_ITEMS {
                break;
            }
            if err != ERROR_SUCCESS {
                idx += 1;
                continue;
            }
            let mut data = vec![0u8; data_len as usize];
            let mut name_len2 = name_buf.len() as u32;
            let mut data_len2 = data_len;
            let err2 = unsafe {
                RegEnumValueW(
                    hkey,
                    idx,
                    Some(PWSTR(name_buf.as_mut_ptr())),
                    &mut name_len2,
                    None,
                    Some(&mut reg_type),
                    if data.is_empty() {
                        None
                    } else {
                        Some(data.as_mut_ptr())
                    },
                    Some(&mut data_len2),
                )
            };
            if err2 == ERROR_SUCCESS {
                let name = String::from_utf16_lossy(&name_buf[..name_len2 as usize]);
                data.truncate(data_len2 as usize);
                out.push(BackupRegValue {
                    name,
                    reg_type,
                    data_base64: B64.encode(&data),
                });
            }
            idx += 1;
        }
        out
    }

    fn inspect_endpoint_fx(device_guid: &str) -> (EndpointApoStatus, String) {
        let subkey = format!(r"{MMDEVICES_RENDER_REG_PATH}\{device_guid}\FxProperties");
        let w = to_wide(&subkey);
        let mut hkey = HKEY::default();
        let err = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(w.as_ptr()), None, KEY_READ, &mut hkey) };
        if err != ERROR_SUCCESS {
            return (EndpointApoStatus::NotInstalled, "No OEM APO".into());
        }

        let marker = reg_query_sz(hkey, REG_PRISM_MARKER);
        let efx = reg_query_sz(hkey, REG_PKEY_FX_ENDPOINT_EFFECT);
        let mfx = reg_query_sz(hkey, REG_PKEY_FX_MODE_EFFECT);
        let postmix = reg_query_sz(hkey, REG_PKEY_FX_POSTMIX);
        let friendly = reg_query_sz(hkey, REG_PKEY_FX_FRIENDLY_NAME);
        let disabled = reg_query_dword(hkey, REG_PKEY_DISABLE_SYSFX).unwrap_or(0);
        unsafe {
            let _ = RegCloseKey(hkey);
        }

        let matches_clsid = |v: &Option<String>| {
            v.as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(PRISM_APO_CLSID_STR))
        };

        let status = if matches_clsid(&efx) {
            if disabled != 0 {
                EndpointApoStatus::NeedsRepair("Windows 'Disable Audio Enhancements' is enabled".into())
            } else {
                EndpointApoStatus::Active(ApoInstallMode::SfxEfx)
            }
        } else if matches_clsid(&mfx) {
            if disabled != 0 {
                EndpointApoStatus::NeedsRepair("Windows 'Disable Audio Enhancements' is enabled".into())
            } else {
                EndpointApoStatus::Active(ApoInstallMode::SfxMfx)
            }
        } else if matches_clsid(&postmix) {
            if disabled != 0 {
                EndpointApoStatus::NeedsRepair("Windows 'Disable Audio Enhancements' is enabled".into())
            } else {
                EndpointApoStatus::Active(ApoInstallMode::LfxGfx)
            }
        } else if marker.is_some() {
            EndpointApoStatus::NeedsRepair("Audio driver update overwrote APO keys".into())
        } else {
            EndpointApoStatus::NotInstalled
        };

        let oem = friendly.unwrap_or_else(|| {
            if efx.is_some() || mfx.is_some() {
                "OEM SFX/MFX/EFX APO".into()
            } else if postmix.is_some() {
                "OEM LFX/GFX APO".into()
            } else {
                "Standard Windows Audio".into()
            }
        });

        (status, oem)
    }

    pub fn enumerate_render_endpoints(paths: &PrismPaths) -> Result<Vec<AudioEndpointInfo>, InstallerError> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| win_err("CoCreateInstance(MMDeviceEnumerator)", e))?;

            let default_id = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .ok()
                .and_then(|dev| dev.GetId().ok())
                .map(|pw| {
                    let s = pw.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(pw.0 as *const c_void));
                    s
                })
                .unwrap_or_default();

            let collection = enumerator
                .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
                .map_err(|e| win_err("EnumAudioEndpoints", e))?;
            let count = collection
                .GetCount()
                .map_err(|e| win_err("IMMDeviceCollection::GetCount", e))?;

            let mut results = Vec::with_capacity(count as usize);
            for i in 0..count {
                let Ok(device) = collection.Item(i) else {
                    continue;
                };
                let Ok(pw_id) = device.GetId() else {
                    continue;
                };
                let endpoint_id = pw_id.to_string().unwrap_or_default();
                CoTaskMemFree(Some(pw_id.0 as *const c_void));

                let device_guid = endpoint_id
                    .rsplit('.')
                    .next()
                    .unwrap_or(&endpoint_id)
                    .to_string();

                let friendly_name = device
                    .OpenPropertyStore(STGM_READ)
                    .ok()
                    .and_then(|store| {
                        let mut prop = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
                        let text = prop.to_string();
                        let _ = PropVariantClear(&mut prop);
                        if text.is_empty() {
                            None
                        } else {
                            Some(text)
                        }
                    })
                    .unwrap_or_else(|| format!("Audio Render Device {}", i + 1));

                let (status, oem_fx_summary) = inspect_endpoint_fx(&device_guid);
                let has_backup = backup_file_for_guid(paths, &device_guid).exists();

                results.push(AudioEndpointInfo {
                    is_default: endpoint_id.eq_ignore_ascii_case(&default_id),
                    endpoint_id,
                    device_guid,
                    friendly_name,
                    status,
                    has_backup,
                    oem_fx_summary,
                });
            }

            // Sort default device first, then alphabetically.
            results.sort_by(|a, b| {
                b.is_default
                    .cmp(&a.is_default)
                    .then_with(|| a.friendly_name.cmp(&b.friendly_name))
            });
            Ok(results)
        }
    }

    pub fn install_prism_apo_on_endpoint(
        device_guid: &str,
        friendly_name: &str,
        mode: ApoInstallMode,
        source_dll: &Path,
        paths: &PrismPaths,
    ) -> Result<(), InstallerError> {
        if !is_process_elevated() {
            return Err(InstallerError::ElevationRequired);
        }

        let staged_dll = stage_apo_dll(source_dll, paths)?;
        register_com_server(&staged_dll)?;

        let fx_subkey = format!(r"{MMDEVICES_RENDER_REG_PATH}\{device_guid}\FxProperties");
        let _ = take_registry_ownership(&fx_subkey);

        let hkey = reg_create_key(&fx_subkey)?;

        // Backup original OEM FxProperties ONLY if no backup exists yet (never overwrite OEM state!).
        let backup_path = backup_file_for_guid(paths, device_guid);
        if !backup_path.exists() {
            let values = read_all_reg_values(hkey);
            let backup = FxBackup {
                device_guid: device_guid.to_string(),
                friendly_name: friendly_name.to_string(),
                values,
            };
            let json = serde_json::to_vec_pretty(&backup)?;
            PrismPaths::atomic_write(&backup_path, &json)?;
        }

        let write_result = (|| -> Result<(), InstallerError> {
            // Enable SysFx enhancements (0 = enabled).
            reg_set_dword(hkey, REG_PKEY_DISABLE_SYSFX, 0)?;
            reg_set_sz(hkey, Some(REG_PKEY_FX_FRIENDLY_NAME), "PrismAPO High-Fidelity DSP")?;
            reg_set_sz(hkey, Some(REG_PRISM_MARKER), mode.cli_key())?;

            // Clear any previous PrismAPO/conflicting composite keys before writing the chosen mode.
            reg_delete_value_ignore_missing(hkey, REG_PKEY_COMPOSITE_FX_STREAM);
            reg_delete_value_ignore_missing(hkey, REG_PKEY_COMPOSITE_FX_MODE);
            reg_delete_value_ignore_missing(hkey, REG_PKEY_COMPOSITE_FX_ENDPOINT);

            match mode {
                ApoInstallMode::SfxEfx => {
                    reg_delete_value_ignore_missing(hkey, REG_PKEY_FX_PREMIX);
                    reg_delete_value_ignore_missing(hkey, REG_PKEY_FX_POSTMIX);
                    reg_delete_value_ignore_missing(hkey, REG_PKEY_FX_MODE_EFFECT);
                    reg_set_sz(hkey, Some(REG_PKEY_FX_ENDPOINT_EFFECT), PRISM_APO_CLSID_STR)?;
                    reg_set_multi_sz(hkey, REG_PKEY_EFX_MODES, &SUPPORTED_PROCESSING_MODES)?;
                }
                ApoInstallMode::SfxMfx => {
                    reg_delete_value_ignore_missing(hkey, REG_PKEY_FX_PREMIX);
                    reg_delete_value_ignore_missing(hkey, REG_PKEY_FX_POSTMIX);
                    reg_delete_value_ignore_missing(hkey, REG_PKEY_FX_ENDPOINT_EFFECT);
                    reg_set_sz(hkey, Some(REG_PKEY_FX_MODE_EFFECT), PRISM_APO_CLSID_STR)?;
                    reg_set_multi_sz(hkey, REG_PKEY_MFX_MODES, &SUPPORTED_PROCESSING_MODES)?;
                }
                ApoInstallMode::LfxGfx => {
                    reg_delete_value_ignore_missing(hkey, REG_PKEY_FX_STREAM_EFFECT);
                    reg_delete_value_ignore_missing(hkey, REG_PKEY_FX_MODE_EFFECT);
                    reg_delete_value_ignore_missing(hkey, REG_PKEY_FX_ENDPOINT_EFFECT);
                    reg_delete_value_ignore_missing(hkey, REG_PKEY_SFX_MODES);
                    reg_delete_value_ignore_missing(hkey, REG_PKEY_MFX_MODES);
                    reg_delete_value_ignore_missing(hkey, REG_PKEY_EFX_MODES);
                    reg_set_sz(hkey, Some(REG_PKEY_FX_POSTMIX), PRISM_APO_CLSID_STR)?;
                }
            }
            Ok(())
        })();

        unsafe {
            let _ = RegCloseKey(hkey);
        }
        write_result?;

        restart_windows_audio_service()?;
        Ok(())
    }

    pub fn uninstall_prism_apo_from_endpoint(
        device_guid: &str,
        paths: &PrismPaths,
    ) -> Result<(), InstallerError> {
        if !is_process_elevated() {
            return Err(InstallerError::ElevationRequired);
        }

        let fx_subkey = format!(r"{MMDEVICES_RENDER_REG_PATH}\{device_guid}\FxProperties");
        let _ = take_registry_ownership(&fx_subkey);

        let w = to_wide(&fx_subkey);
        let mut hkey = HKEY::default();
        let err = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(w.as_ptr()),
                None,
                KEY_READ | KEY_WRITE,
                &mut hkey,
            )
        };
        check_win32("RegOpenKeyExW(FxProperties)", err)?;

        // Remove all current values so restored backup is clean and exact.
        let existing = read_all_reg_values(hkey);
        for v in &existing {
            reg_delete_value_ignore_missing(hkey, &v.name);
        }

        let backup_path = backup_file_for_guid(paths, device_guid);
        if backup_path.exists() {
            if let Ok(bytes) = std::fs::read(&backup_path) {
                if let Ok(backup) = serde_json::from_slice::<FxBackup>(&bytes) {
                    for val in backup.values {
                        if let Ok(raw) = B64.decode(&val.data_base64) {
                            let wname = to_wide(&val.name);
                            let _ = unsafe {
                                RegSetValueExW(
                                    hkey,
                                    PCWSTR(wname.as_ptr()),
                                    None,
                                    REG_VALUE_TYPE(val.reg_type),
                                    if raw.is_empty() && val.reg_type != REG_BINARY.0 {
                                        None
                                    } else {
                                        Some(&raw)
                                    },
                                )
                            };
                        }
                    }
                }
            }
        }

        unsafe {
            let _ = RegCloseKey(hkey);
        }
        restart_windows_audio_service()?;
        Ok(())
    }

    pub fn restart_windows_audio_service() -> Result<(), InstallerError> {
        if !is_process_elevated() {
            return Err(InstallerError::ElevationRequired);
        }
        unsafe {
            let scm = OpenSCManagerW(None, None, SC_MANAGER_CONNECT)
                .map_err(|e| win_err("OpenSCManagerW", e))?;
            let svc_name = to_wide("Audiosrv");
            let svc = OpenServiceW(
                scm,
                PCWSTR(svc_name.as_ptr()),
                SERVICE_STOP | SERVICE_START | SERVICE_QUERY_STATUS,
            );
            let svc = match svc {
                Ok(s) => s,
                Err(e) => {
                    let _ = CloseServiceHandle(scm);
                    return Err(win_err("OpenServiceW(Audiosrv)", e));
                }
            };

            let mut status = SERVICE_STATUS::default();
            let _ = ControlService(svc, SERVICE_CONTROL_STOP, &mut status);

            let stop_deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < stop_deadline {
                if QueryServiceStatus(svc, &mut status).is_ok()
                    && status.dwCurrentState == SERVICE_STOPPED
                {
                    break;
                }
                thread::sleep(Duration::from_millis(150));
            }

            let start_res = StartServiceW(svc, None);
            if start_res.is_ok() {
                let start_deadline = Instant::now() + Duration::from_secs(8);
                while Instant::now() < start_deadline {
                    if QueryServiceStatus(svc, &mut status).is_ok()
                        && status.dwCurrentState == SERVICE_RUNNING
                    {
                        break;
                    }
                    thread::sleep(Duration::from_millis(150));
                }
            }

            let _ = CloseServiceHandle(svc);
            let _ = CloseServiceHandle(scm);
            start_res.map_err(|e| win_err("StartServiceW(Audiosrv)", e))
        }
    }
}

// ============================================================================
// Non-Windows (Linux / Dev Preview) Fallback Implementation
// ============================================================================
#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn is_process_elevated() -> bool {
        false
    }

    pub fn launch_elevated_action(_args: &str) -> Result<(), InstallerError> {
        Err(InstallerError::WinApi {
            context: "UAC Elevation".into(),
            detail: "Windows APO installation is only available when running on Windows".into(),
        })
    }

    pub fn stage_apo_dll(source_dll: &Path, paths: &PrismPaths) -> Result<PathBuf, InstallerError> {
        paths.ensure_dirs()?;
        if source_dll.exists() && source_dll != paths.staged_apo_dll {
            std::fs::copy(source_dll, &paths.staged_apo_dll)?;
        }
        Ok(paths.staged_apo_dll.clone())
    }

    pub fn register_com_server(_dll_path: &Path) -> Result<(), InstallerError> {
        Ok(())
    }

    pub fn unregister_com_server() -> Result<(), InstallerError> {
        Ok(())
    }

    pub fn enumerate_render_endpoints(_paths: &PrismPaths) -> Result<Vec<AudioEndpointInfo>, InstallerError> {
        Ok(vec![
            AudioEndpointInfo {
                endpoint_id: "{0.0.0.00000000}.{11111111-2222-3333-4444-555555555555}".into(),
                device_guid: "{11111111-2222-3333-4444-555555555555}".into(),
                friendly_name: "Preview: Studio Headphones (USB DAC)".into(),
                is_default: true,
                status: EndpointApoStatus::NotInstalled,
                has_backup: false,
                oem_fx_summary: "Simulated Endpoint (Linux Preview)".into(),
            },
            AudioEndpointInfo {
                endpoint_id: "{0.0.0.00000000}.{aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee}".into(),
                device_guid: "{aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee}".into(),
                friendly_name: "Preview: 7.1 Surround AVR (HDMI)".into(),
                is_default: false,
                status: EndpointApoStatus::NotInstalled,
                has_backup: false,
                oem_fx_summary: "Simulated Endpoint (Linux Preview)".into(),
            },
        ])
    }

    pub fn install_prism_apo_on_endpoint(
        _device_guid: &str,
        _friendly_name: &str,
        _mode: ApoInstallMode,
        _source_dll: &Path,
        _paths: &PrismPaths,
    ) -> Result<(), InstallerError> {
        Err(InstallerError::WinApi {
            context: "Install APO".into(),
            detail: "Run prism-apo.exe on Windows 10/11 to install prism_apo.dll on audio devices".into(),
        })
    }

    pub fn uninstall_prism_apo_from_endpoint(
        _device_guid: &str,
        _paths: &PrismPaths,
    ) -> Result<(), InstallerError> {
        Err(InstallerError::WinApi {
            context: "Uninstall APO".into(),
            detail: "Run prism-apo.exe on Windows 10/11 to uninstall prism_apo.dll".into(),
        })
    }

    pub fn restart_windows_audio_service() -> Result<(), InstallerError> {
        Err(InstallerError::WinApi {
            context: "Restart Audiosrv".into(),
            detail: "Only available on Windows".into(),
        })
    }
}

pub use imp::{
    enumerate_render_endpoints, install_prism_apo_on_endpoint, is_process_elevated,
    launch_elevated_action, register_com_server, restart_windows_audio_service, stage_apo_dll,
    uninstall_prism_apo_from_endpoint, unregister_com_server,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_key_round_trips_modes() {
        for mode in [
            ApoInstallMode::SfxEfx,
            ApoInstallMode::SfxMfx,
            ApoInstallMode::LfxGfx,
        ] {
            assert_eq!(ApoInstallMode::from_cli_key(mode.cli_key()), mode);
        }
    }
}
