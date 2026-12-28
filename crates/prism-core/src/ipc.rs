use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Shared memory section names used between `prism_apo.dll` (`audiodg.exe`, LocalService)
/// and `prism-apo.exe` (desktop user session).
pub const TELEMETRY_SHM_NAME: &str = "Global\\PrismAPO_Telemetry_v1";
pub const AUDIO_BRIDGE_SHM_NAME: &str = "Global\\PrismAPO_AudioBridge_v1";

pub const SPECTRUM_BINS: usize = 64;
pub const MAX_BRIDGE_CHANNELS: usize = 8;
pub const MAX_BRIDGE_FRAMES: usize = 2048;

pub const PRISM_SHM_MAGIC: u32 = 0x5052_534D; // "PRSM"
pub const PRISM_SHM_VERSION: u32 = 1;

/// Fixed-layout shared memory structure for lock-free live telemetry (APO -> GUI)
/// and instant config hot-reload notifications (GUI -> APO).
#[repr(C)]
pub struct PrismTelemetryShm {
    pub magic: u32,
    pub version: u32,
    /// Incremented by the GUI whenever `active_config.json` is atomically rewritten.
    pub config_generation: AtomicU64,
    /// Incremented by the APO on every processed audio buffer so the GUI knows the APO is live.
    pub apo_heartbeat: AtomicU64,
    /// Current stream sample rate reported by `audiodg.exe`.
    pub sample_rate: AtomicU32,
    /// Current stream channel count reported by `audiodg.exe`.
    pub channels: AtomicU32,
    /// Master bypass fast-toggle mirrored atomically without waiting for JSON disk reload.
    pub fast_bypass: AtomicU32,
    /// 1 if the user-session VST2/VST3 plugin bridge worker is currently alive & serving audio.
    pub plugin_bridge_ready: AtomicU32,
    /// Lock-free sequence counter (odd while APO writes telemetry floats, even when stable).
    pub telemetry_seq: AtomicU32,
    pub cpu_load_permille: AtomicU32,
    /// Peak levels in dBFS (-96.0 .. +12.0) stored as f32 bits via u32 atomics.
    pub input_peak_db_bits: [AtomicU32; 8],
    pub output_peak_db_bits: [AtomicU32; 8],
    pub gain_reduction_db_bits: AtomicU32,
    /// 64 logarithmically-spaced RTA spectrum bars (20 Hz .. 20 kHz) in dBFS.
    pub spectrum_db_bits: [AtomicU32; SPECTRUM_BINS],
}

/// Snapshot copied safely by the GUI from `PrismTelemetryShm`.
#[derive(Debug, Clone)]
pub struct TelemetrySnapshot {
    pub apo_heartbeat: u64,
    pub sample_rate: u32,
    pub channels: u32,
    pub cpu_load_pct: f32,
    pub input_peak_db: [f32; 8],
    pub output_peak_db: [f32; 8],
    pub gain_reduction_db: f32,
    pub spectrum_db: [f32; SPECTRUM_BINS],
    pub plugin_bridge_ready: bool,
}

impl Default for TelemetrySnapshot {
    fn default() -> Self {
        Self {
            apo_heartbeat: 0,
            sample_rate: 48_000,
            channels: 2,
            cpu_load_pct: 0.0,
            input_peak_db: [-96.0; 8],
            output_peak_db: [-96.0; 8],
            gain_reduction_db: 0.0,
            spectrum_db: [-96.0; SPECTRUM_BINS],
            plugin_bridge_ready: false,
        }
    }
}

impl PrismTelemetryShm {
    pub fn init_in_place(&self) {
        if self.magic != PRISM_SHM_MAGIC || self.version != PRISM_SHM_VERSION {
            let neg96 = (-96.0_f32).to_bits();
            for p in &self.input_peak_db_bits {
                p.store(neg96, Ordering::Relaxed);
            }
            for p in &self.output_peak_db_bits {
                p.store(neg96, Ordering::Relaxed);
            }
            for s in &self.spectrum_db_bits {
                s.store(neg96, Ordering::Relaxed);
            }
            self.gain_reduction_db_bits
                .store(0.0_f32.to_bits(), Ordering::Relaxed);
            self.sample_rate.store(48_000, Ordering::Relaxed);
            self.channels.store(2, Ordering::Relaxed);
        }
    }

    pub fn bump_config_generation(&self) -> u64 {
        self.config_generation.fetch_add(1, Ordering::Release) + 1
    }

    pub fn write_telemetry(
        &self,
        sample_rate: u32,
        channels: u32,
        cpu_load_pct: f32,
        input_peak_db: &[f32; 8],
        output_peak_db: &[f32; 8],
        gain_reduction_db: f32,
        spectrum_db: &[f32; SPECTRUM_BINS],
    ) {
        self.telemetry_seq.fetch_add(1, Ordering::Acquire);
        self.sample_rate.store(sample_rate, Ordering::Relaxed);
        self.channels.store(channels, Ordering::Relaxed);
        self.cpu_load_permille
            .store((cpu_load_pct.clamp(0.0, 100.0) * 10.0) as u32, Ordering::Relaxed);
        for i in 0..8 {
            self.input_peak_db_bits[i].store(input_peak_db[i].to_bits(), Ordering::Relaxed);
            self.output_peak_db_bits[i].store(output_peak_db[i].to_bits(), Ordering::Relaxed);
        }
        self.gain_reduction_db_bits
            .store(gain_reduction_db.to_bits(), Ordering::Relaxed);
        for i in 0..SPECTRUM_BINS {
            self.spectrum_db_bits[i].store(spectrum_db[i].to_bits(), Ordering::Relaxed);
        }
        self.apo_heartbeat.fetch_add(1, Ordering::Release);
        self.telemetry_seq.fetch_add(1, Ordering::Release);
    }

    pub fn read_snapshot(&self) -> TelemetrySnapshot {
        let mut snap = TelemetrySnapshot {
            apo_heartbeat: self.apo_heartbeat.load(Ordering::Acquire),
            sample_rate: self.sample_rate.load(Ordering::Relaxed),
            channels: self.channels.load(Ordering::Relaxed),
            cpu_load_pct: (self.cpu_load_permille.load(Ordering::Relaxed) as f32) / 10.0,
            gain_reduction_db: f32::from_bits(
                self.gain_reduction_db_bits.load(Ordering::Relaxed),
            ),
            plugin_bridge_ready: self.plugin_bridge_ready.load(Ordering::Acquire) != 0,
            ..TelemetrySnapshot::default()
        };
        for i in 0..8 {
            snap.input_peak_db[i] =
                f32::from_bits(self.input_peak_db_bits[i].load(Ordering::Relaxed));
            snap.output_peak_db[i] =
                f32::from_bits(self.output_peak_db_bits[i].load(Ordering::Relaxed));
        }
        for i in 0..SPECTRUM_BINS {
            snap.spectrum_db[i] = f32::from_bits(self.spectrum_db_bits[i].load(Ordering::Relaxed));
        }
        snap
    }
}

/// State machine for the lock-free shared-memory VST2/VST3 audio bridge between
/// `prism_apo.dll` (producer) and user-session `prism-apo.exe` (consumer/processor).
pub const BRIDGE_IDLE: u32 = 0;
pub const BRIDGE_REQUEST_READY: u32 = 1;
pub const BRIDGE_RESPONSE_READY: u32 = 2;

#[repr(C)]
pub struct AudioBridgeHeader {
    pub magic: u32,
    pub version: u32,
    /// `BRIDGE_IDLE`, `BRIDGE_REQUEST_READY`, or `BRIDGE_RESPONSE_READY`.
    pub state: AtomicU32,
    /// Set to 1 by the user-mode plugin host when active & ready to process.
    pub host_alive: AtomicU32,
    pub sample_rate: AtomicU32,
    pub channels: AtomicU32,
    pub frames: AtomicU32,
    pub sequence: AtomicU64,
    /// Incremented whenever the host times out so the GUI can display a bypass warning.
    pub timeout_count: AtomicU64,
}

#[repr(C)]
pub struct AudioBridgeBlock {
    pub header: AudioBridgeHeader,
    /// Interleaved f32 audio samples sent from APO -> Plugin Host.
    pub input: [f32; MAX_BRIDGE_FRAMES * MAX_BRIDGE_CHANNELS],
    /// Interleaved f32 audio samples returned from Plugin Host -> APO.
    pub output: [f32; MAX_BRIDGE_FRAMES * MAX_BRIDGE_CHANNELS],
}

/// Cross-platform RAII handle to a mapped shared-memory block (`T`).
///
/// On Windows, maps a named section (`CreateFileMappingW`) with an SDDL DACL allowing
/// `SYSTEM`, `Administrators`, `LOCAL SERVICE` (`audiodg.exe`), and `Authenticated Users`.
/// On non-Windows platforms (Linux tests/dev), falls back to a heap-allocated `Box<T>`.
pub struct ShmHandle<T> {
    ptr: *mut T,
    #[cfg(windows)]
    mapping_handle: windows::Win32::Foundation::HANDLE,
    #[cfg(not(windows))]
    _owned: Box<T>,
}

// SAFETY: `T` contains only `#[repr(C)]` plain primitives and atomics intended for IPC.
unsafe impl<T: Send> Send for ShmHandle<T> {}
unsafe impl<T: Sync> Sync for ShmHandle<T> {}

impl<T> ShmHandle<T> {
    pub fn as_ref(&self) -> &T {
        unsafe { &*self.ptr }
    }

    pub fn as_mut(&mut self) -> &mut T {
        unsafe { &mut *self.ptr }
    }

    /// Open or create a named shared memory region.
    pub fn open_or_create(name: &str) -> std::io::Result<Self> {
        #[cfg(windows)]
        {
            Self::open_or_create_windows(name)
        }
        #[cfg(not(windows))]
        {
            let _ = name;
            // SAFETY: Both `PrismTelemetryShm` and `AudioBridgeBlock` are valid zero-initialized.
            let mut boxed: Box<T> = unsafe { Box::new(std::mem::zeroed()) };
            let ptr: *mut T = &mut *boxed;
            Ok(Self {
                ptr,
                _owned: boxed,
            })
        }
    }

    #[cfg(windows)]
    fn open_or_create_windows(name: &str) -> std::io::Result<Self> {
        use std::ffi::c_void;
        use std::mem::size_of;
        use windows::core::{PCWSTR, PWSTR};
        use windows::Win32::Foundation::{CloseHandle, GetLastError, INVALID_HANDLE_VALUE, LocalFree, HLOCAL};
        use windows::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
        use windows::Win32::System::Memory::{
            CreateFileMappingW, MapViewOfFile, OpenFileMappingW, FILE_MAP_ALL_ACCESS,
            PAGE_READWRITE,
        };

        let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let size = size_of::<T>();

        unsafe {
            // Try opening an existing section first (works across LocalService <-> User sessions).
            let existing = OpenFileMappingW(
                FILE_MAP_ALL_ACCESS.0,
                false,
                PCWSTR::from_raw(wide_name.as_ptr()),
            );

            let handle = match existing {
                Ok(h) if !h.is_invalid() => h,
                _ => {
                    // Build a permissive local-machine DACL so audiodg.exe (LocalService)
                    // and the logged-in desktop user can both map the section.
                    let sddl: Vec<u16> = "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;LS)(A;;GA;;;AU)"
                        .encode_utf16()
                        .chain(std::iter::once(0))
                        .collect();
                    let mut sd = PSECURITY_DESCRIPTOR::default();
                    let sd_ok = ConvertStringSecurityDescriptorToSecurityDescriptorW(
                        PCWSTR::from_raw(sddl.as_ptr()),
                        SDDL_REVISION_1,
                        &mut sd,
                        None,
                    )
                    .is_ok();

                    let sa = SECURITY_ATTRIBUTES {
                        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                        lpSecurityDescriptor: if sd_ok { sd.0 } else { std::ptr::null_mut() },
                        bInheritHandle: false.into(),
                    };

                    let created = CreateFileMappingW(
                        INVALID_HANDLE_VALUE,
                        if sd_ok { Some(&sa) } else { None },
                        PAGE_READWRITE,
                        ((size as u64) >> 32) as u32,
                        (size as u64 & 0xFFFF_FFFF) as u32,
                        PCWSTR::from_raw(wide_name.as_ptr()),
                    );

                    if sd_ok && !sd.0.is_null() {
                        let _ = LocalFree(Some(HLOCAL(sd.0)));
                    }

                    match created {
                        Ok(h) if !h.is_invalid() => h,
                        _ => {
                            // Fall back to `Local\` namespace if the process lacks SeCreateGlobalPrivilege.
                            let local_name = name.replace("Global\\", "Local\\");
                            let wide_local: Vec<u16> = local_name
                                .encode_utf16()
                                .chain(std::iter::once(0))
                                .collect();
                            let _ = PWSTR::null();
                            CreateFileMappingW(
                                INVALID_HANDLE_VALUE,
                                None,
                                PAGE_READWRITE,
                                ((size as u64) >> 32) as u32,
                                (size as u64 & 0xFFFF_FFFF) as u32,
                                PCWSTR::from_raw(wide_local.as_ptr()),
                            )
                            .map_err(|_| {
                                std::io::Error::from_raw_os_error(GetLastError().0 as i32)
                            })?
                        }
                    }
                }
            };

            let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, size);
            if view.Value.is_null() {
                let err = std::io::Error::from_raw_os_error(GetLastError().0 as i32);
                let _ = CloseHandle(handle);
                return Err(err);
            }

            let ptr = view.Value as *mut c_void as *mut T;
            Ok(Self {
                ptr,
                mapping_handle: handle,
            })
        }
    }
}

impl<T> Drop for ShmHandle<T> {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Memory::{UnmapViewOfFile, MEMORY_MAPPED_VIEW_ADDRESS};
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.ptr as *mut std::ffi::c_void,
            });
            let _ = CloseHandle(self.mapping_handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_round_trip_works() {
        let shm = ShmHandle::<PrismTelemetryShm>::open_or_create(TELEMETRY_SHM_NAME).unwrap();
        shm.as_ref().init_in_place();
        let peaks_in = [-6.0, -7.5, -96.0, -96.0, -96.0, -96.0, -96.0, -96.0];
        let peaks_out = [-3.0, -4.5, -96.0, -96.0, -96.0, -96.0, -96.0, -96.0];
        let spec = [-40.0; SPECTRUM_BINS];
        shm.as_ref()
            .write_telemetry(96_000, 8, 2.5, &peaks_in, &peaks_out, -1.2, &spec);
        let snap = shm.as_ref().read_snapshot();
        assert_eq!(snap.sample_rate, 96_000);
        assert_eq!(snap.channels, 8);
        assert!((snap.cpu_load_pct - 2.5).abs() < 0.11);
        assert!((snap.input_peak_db[0] - (-6.0)).abs() < 1e-4);
        assert!((snap.output_peak_db[0] - (-3.0)).abs() < 1e-4);
        assert!((snap.gain_reduction_db - (-1.2)).abs() < 1e-4);
    }
}
