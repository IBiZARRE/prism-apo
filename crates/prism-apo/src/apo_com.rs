//! Native Windows Audio Processing Object (APO) COM server (`prism_apo.dll`).
//!
//! Loaded inside `audiodg.exe` (`NT AUTHORITY\LOCAL SERVICE`), processes all
//! Windows audio streams in 64-bit float via `PrismDspEngine`, communicates
//! lock-free telemetry/hot-reload via `Global\PrismAPO_Telemetry_v1`, and
//! optionally delegates VST2/VST3 plugin processing to the user-session
//! `prism-apo.exe` host via `Global\PrismAPO_AudioBridge_v1` with a strict
//! 2.5 ms real-time timeout.

#![cfg(windows)]

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use parking_lot::Mutex;
use prism_core::ipc::{
    AudioBridgeBlock, PrismTelemetryShm, ShmHandle, AUDIO_BRIDGE_SHM_NAME, BRIDGE_IDLE,
    BRIDGE_REQUEST_READY, BRIDGE_RESPONSE_READY, MAX_BRIDGE_CHANNELS, MAX_BRIDGE_FRAMES,
    TELEMETRY_SHM_NAME,
};
use prism_core::{AppConfig, PrismPaths, RackConfig};
use prism_dsp::PrismDspEngine;
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_INVALIDARG, E_OUTOFMEMORY, E_POINTER,
    HANDLE, HMODULE, S_FALSE, S_OK,
};
use windows::Win32::Media::Audio::Apo::{
    APOInitBaseStruct, APOInitSystemEffects, IAudioMediaType, IAudioProcessingObject,
    IAudioProcessingObjectConfiguration, IAudioProcessingObjectConfiguration_Impl,
    IAudioProcessingObjectRT, IAudioProcessingObjectRT_Impl, IAudioProcessingObject_Impl,
    IAudioSystemEffects, IAudioSystemEffects2, IAudioSystemEffects2_Impl, IAudioSystemEffects_Impl,
    APOERR_ALREADY_INITIALIZED, APOERR_APO_LOCKED, APOERR_FORMAT_NOT_SUPPORTED,
    APOERR_INVALID_APO_CLSID, APOERR_NOT_INITIALIZED, APOERR_NUM_CONNECTIONS_INVALID,
    APO_CONNECTION_DESCRIPTOR, APO_CONNECTION_PROPERTY, APO_FLAG, APO_FLAG_BITSPERSAMPLE_MUST_MATCH,
    APO_FLAG_FRAMESPERSECOND_MUST_MATCH, APO_FLAG_INPLACE, APO_FLAG_SAMPLESPERFRAME_MUST_MATCH,
    APO_REG_PROPERTIES, BUFFER_SILENT, BUFFER_VALID, UNCOMPRESSEDAUDIOFORMAT,
};
use windows::Win32::System::Com::{
    CoTaskMemAlloc, CoTaskMemFree, IClassFactory, IClassFactory_Impl,
};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows_core::{implement, Error, Interface, Ref, Result, BOOL, GUID, HRESULT};

use crate::guids::{PRISM_APO_CLSID, PRISM_APO_EFFECT_ID};
use crate::installer;

/// `KSDATAFORMAT_SUBTYPE_IEEE_FLOAT` (`{00000003-0000-0010-8000-00aa00389b71}`).
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
    GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

const DLL_PROCESS_ATTACH: u32 = 1;

static DLL_HMODULE: AtomicUsize = AtomicUsize::new(0);
static DLL_INSTANCE_COUNT: AtomicI32 = AtomicI32::new(0);
static DLL_LOCK_COUNT: AtomicI32 = AtomicI32::new(0);

/// Lean APO-side shared-memory audio bridge client (avoids linking VST crates into `audiodg.exe`).
struct ApoBridgeClient {
    shm: Option<ShmHandle<AudioBridgeBlock>>,
}

impl ApoBridgeClient {
    fn connect() -> Self {
        Self {
            shm: ShmHandle::<AudioBridgeBlock>::open_or_create(AUDIO_BRIDGE_SHM_NAME).ok(),
        }
    }

    fn process_planar(&mut self, channels: &mut [Vec<f64>], num_frames: usize, sample_rate: u32) {
        let Some(ref mut shm) = self.shm else {
            return;
        };
        let block = shm.as_mut();
        if block.header.host_alive.load(Ordering::Acquire) == 0 {
            return;
        }
        let ch = channels.len().min(MAX_BRIDGE_CHANNELS);
        if ch == 0 || num_frames == 0 || num_frames > MAX_BRIDGE_FRAMES {
            return;
        }
        if block.header.state.load(Ordering::Acquire) != BRIDGE_IDLE {
            block.header.timeout_count.fetch_add(1, Ordering::Relaxed);
            return;
        }

        for f in 0..num_frames {
            let base = f * ch;
            for c in 0..ch {
                block.input[base + c] = channels[c][f] as f32;
            }
        }
        block.header.sample_rate.store(sample_rate, Ordering::Relaxed);
        block.header.channels.store(ch as u32, Ordering::Relaxed);
        block.header.frames.store(num_frames as u32, Ordering::Relaxed);
        block.header.sequence.fetch_add(1, Ordering::Relaxed);
        block
            .header
            .state
            .store(BRIDGE_REQUEST_READY, Ordering::Release);

        // Strict 2.5 ms real-time budget so an unresponsive VST never causes WASAPI glitches.
        let deadline = Instant::now() + Duration::from_micros(2500);
        let mut spins = 0u32;
        while block.header.state.load(Ordering::Acquire) != BRIDGE_RESPONSE_READY {
            if spins < 200 {
                std::hint::spin_loop();
                spins += 1;
            } else if Instant::now() >= deadline {
                block.header.timeout_count.fetch_add(1, Ordering::Relaxed);
                block.header.state.store(BRIDGE_IDLE, Ordering::Release);
                return;
            } else {
                thread::yield_now();
            }
        }

        for f in 0..num_frames {
            let base = f * ch;
            for c in 0..ch {
                let y = f64::from(block.output[base + c]);
                if y.is_finite() {
                    channels[c][f] = y;
                }
            }
        }
        block.header.state.store(BRIDGE_IDLE, Ordering::Release);
    }
}

/// Off-audio-thread config synchronization state shared with the watcher thread.
struct ConfigSyncState {
    pending_config: Mutex<Option<RackConfig>>,
    stop_flag: AtomicBool,
    last_applied_gen: AtomicU64,
}

struct ApoRuntimeState {
    initialized: bool,
    locked: bool,
    sample_rate: u32,
    channels: usize,
    engine: PrismDspEngine,
    bridge: ApoBridgeClient,
    telemetry_shm: Option<ShmHandle<PrismTelemetryShm>>,
    watcher: Option<JoinHandle<()>>,
}

#[implement(
    IAudioProcessingObject,
    IAudioProcessingObjectConfiguration,
    IAudioProcessingObjectRT,
    IAudioSystemEffects2
)]
pub struct PrismApo {
    state: Mutex<ApoRuntimeState>,
    sync: Arc<ConfigSyncState>,
}

impl PrismApo {
    fn new() -> Self {
        DLL_INSTANCE_COUNT.fetch_add(1, Ordering::SeqCst);
        let initial_config = load_active_config_or_default(&PrismPaths::discover(), None);
        Self {
            state: Mutex::new(ApoRuntimeState {
                initialized: false,
                locked: false,
                sample_rate: 48_000,
                channels: 2,
                engine: PrismDspEngine::new(48_000, 2, initial_config),
                bridge: ApoBridgeClient::connect(),
                telemetry_shm: ShmHandle::<PrismTelemetryShm>::open_or_create(TELEMETRY_SHM_NAME)
                    .ok(),
                watcher: None,
            }),
            sync: Arc::new(ConfigSyncState {
                pending_config: Mutex::new(None),
                stop_flag: AtomicBool::new(false),
                last_applied_gen: AtomicU64::new(0),
            }),
        }
    }

    fn start_config_watcher(&self, state: &mut ApoRuntimeState, endpoint_id: Option<String>) {
        if state.watcher.is_some() {
            return;
        }
        let sync = Arc::clone(&self.sync);
        let paths = PrismPaths::discover();
        let handle = thread::Builder::new()
            .name("PrismAPO-ConfigWatcher".into())
            .spawn(move || {
                let shm = ShmHandle::<PrismTelemetryShm>::open_or_create(TELEMETRY_SHM_NAME).ok();
                let mut last_mtime: Option<SystemTime> = std::fs::metadata(&paths.active_config_file)
                    .and_then(|m| m.modified())
                    .ok();
                let mut last_gen = shm
                    .as_ref()
                    .map(|s| s.as_ref().config_generation.load(Ordering::Acquire))
                    .unwrap_or(0);
                sync.last_applied_gen.store(last_gen, Ordering::Release);

                while !sync.stop_flag.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(20));

                    let current_gen = shm
                        .as_ref()
                        .map(|s| s.as_ref().config_generation.load(Ordering::Acquire))
                        .unwrap_or(last_gen);
                    let current_mtime = std::fs::metadata(&paths.active_config_file)
                        .and_then(|m| m.modified())
                        .ok();

                    if current_gen != last_gen || current_mtime != last_mtime {
                        if let Ok(bytes) = std::fs::read(&paths.active_config_file) {
                            if let Some(cfg) = parse_rack_from_bytes(&bytes, endpoint_id.as_deref()) {
                                *sync.pending_config.lock() = Some(cfg);
                                last_gen = current_gen;
                                last_mtime = current_mtime;
                                sync.last_applied_gen.store(last_gen, Ordering::Release);
                            }
                        }
                    }
                }
            })
            .ok();
        state.watcher = handle;
    }
}

impl Drop for PrismApo {
    fn drop(&mut self) {
        self.sync.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.state.lock().watcher.take() {
            let _ = handle.join();
        }
        DLL_INSTANCE_COUNT.fetch_sub(1, Ordering::SeqCst);
    }
}

fn parse_rack_from_bytes(bytes: &[u8], endpoint_id: Option<&str>) -> Option<RackConfig> {
    if let Ok(app) = serde_json::from_slice::<AppConfig>(bytes) {
        if let Some(id) = endpoint_id {
            if app.device_profiles.contains_key(id) {
                return Some(app.rack_for_endpoint(id).clone());
            }
            if let Some(guid) = id.rsplit('.').next() {
                if app.device_profiles.contains_key(guid) {
                    return Some(app.rack_for_endpoint(guid).clone());
                }
            }
        }
        return Some(app.rack);
    }
    serde_json::from_slice::<RackConfig>(bytes).ok()
}

fn load_active_config_or_default(paths: &PrismPaths, endpoint_id: Option<&str>) -> RackConfig {
    std::fs::read(&paths.active_config_file)
        .ok()
        .and_then(|b| parse_rack_from_bytes(&b, endpoint_id))
        .unwrap_or_default()
}

fn is_supported_float_format(fmt: &UNCOMPRESSEDAUDIOFORMAT) -> bool {
    fmt.guidFormatType == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        && fmt.dwBytesPerSampleContainer == 4
        && fmt.dwValidBitsPerSample == 32
        && (1..=8).contains(&fmt.dwSamplesPerFrame)
        && (8_000.0..=384_000.0).contains(&fmt.fFramesPerSecond)
}

fn write_wide_fixed<const N: usize>(dst: &mut [u16; N], text: &str) {
    dst.fill(0);
    for (slot, code_unit) in dst.iter_mut().take(N - 1).zip(text.encode_utf16()) {
        *slot = code_unit;
    }
}

impl IAudioProcessingObject_Impl for PrismApo_Impl {
    fn Reset(&self) -> Result<()> {
        let mut st = self.state.lock();
        if !st.initialized {
            return Err(Error::from(APOERR_NOT_INITIALIZED));
        }
        st.engine.reset();
        Ok(())
    }

    fn GetLatency(&self) -> Result<i64> {
        let st = self.state.lock();
        if !st.initialized {
            return Err(Error::from(APOERR_NOT_INITIALIZED));
        }
        // Report DSP latency in 100-nanosecond REFERENCE_TIME units (limiter lookahead = 1.5 ms).
        let samples = st.engine.latency_samples() as f64;
        let sr = f64::from(st.sample_rate.max(8_000));
        let ref_time_100ns = ((samples / sr) * 10_000_000.0).round() as i64;
        Ok(ref_time_100ns)
    }

    fn GetRegistrationProperties(&self) -> Result<*mut APO_REG_PROPERTIES> {
        let ifaces: [GUID; 5] = [
            IAudioProcessingObject::IID,
            IAudioProcessingObjectConfiguration::IID,
            IAudioProcessingObjectRT::IID,
            IAudioSystemEffects::IID,
            IAudioSystemEffects2::IID,
        ];
        let extra_bytes = (ifaces.len() - 1) * std::mem::size_of::<GUID>();
        let total_bytes = std::mem::size_of::<APO_REG_PROPERTIES>() + extra_bytes;

        unsafe {
            let raw = CoTaskMemAlloc(total_bytes) as *mut APO_REG_PROPERTIES;
            if raw.is_null() {
                return Err(Error::from(E_OUTOFMEMORY));
            }
            std::ptr::write_bytes(raw as *mut u8, 0, total_bytes);

            let props = &mut *raw;
            props.clsid = PRISM_APO_CLSID;
            props.Flags = APO_FLAG(
                APO_FLAG_INPLACE.0
                    | APO_FLAG_SAMPLESPERFRAME_MUST_MATCH.0
                    | APO_FLAG_FRAMESPERSECOND_MUST_MATCH.0
                    | APO_FLAG_BITSPERSAMPLE_MUST_MATCH.0,
            );
            write_wide_fixed(&mut props.szFriendlyName, "PrismAPO High-Fidelity DSP");
            write_wide_fixed(
                &mut props.szCopyrightInfo,
                "Copyright (c) PrismAPO Contributors (MIT)",
            );
            props.u32MajorVersion = 1;
            props.u32MinorVersion = 0;
            props.u32MinInputConnections = 1;
            props.u32MaxInputConnections = 1;
            props.u32MinOutputConnections = 1;
            props.u32MaxOutputConnections = 1;
            props.u32MaxInstances = u32::MAX;
            props.u32NumAPOInterfaces = ifaces.len() as u32;

            let list_ptr = std::ptr::addr_of_mut!((*raw).iidAPOInterfaceList) as *mut GUID;
            for (idx, iid) in ifaces.iter().enumerate() {
                list_ptr.add(idx).write(*iid);
            }
            Ok(raw)
        }
    }

    fn Initialize(&self, cbdatasize: u32, pbydata: *const u8) -> Result<()> {
        let mut st = self.state.lock();
        if st.initialized {
            return Err(Error::from(APOERR_ALREADY_INITIALIZED));
        }
        if pbydata.is_null() || (cbdatasize as usize) < std::mem::size_of::<APOInitBaseStruct>() {
            return Err(Error::from(E_INVALIDARG));
        }
        let base = unsafe { &*(pbydata as *const APOInitBaseStruct) };
        if base.clsid != PRISM_APO_CLSID {
            return Err(Error::from(APOERR_INVALID_APO_CLSID));
        }

        let endpoint_id =
            if (cbdatasize as usize) >= std::mem::size_of::<APOInitSystemEffects>() {
                let sys_fx = unsafe { &*(pbydata as *const APOInitSystemEffects) };
                sys_fx.pDeviceCollection.as_ref().and_then(|coll| unsafe {
                    let dev = coll.Item(0).ok()?;
                    let pw = dev.GetId().ok()?;
                    let s = pw.to_string().ok();
                    CoTaskMemFree(Some(pw.0 as *const c_void));
                    s
                })
            } else {
                None
            };

        if let Some(ref shm) = st.telemetry_shm {
            shm.as_ref().init_in_place();
        }
        let fresh_cfg = load_active_config_or_default(&PrismPaths::discover(), endpoint_id.as_deref());
        st.engine.apply_config(&fresh_cfg);
        st.initialized = true;
        self.start_config_watcher(&mut st, endpoint_id);
        Ok(())
    }

    fn IsInputFormatSupported(
        &self,
        poppositeformat: Ref<IAudioMediaType>,
        prequestedinputformat: Ref<IAudioMediaType>,
    ) -> Result<IAudioMediaType> {
        let req = prequestedinputformat
            .ok()
            .map_err(|_| Error::from(E_POINTER))?;
        let mut req_fmt = UNCOMPRESSEDAUDIOFORMAT::default();
        unsafe { req.GetUncompressedAudioFormat(&mut req_fmt) }
            .map_err(|_| Error::from(APOERR_FORMAT_NOT_SUPPORTED))?;

        if !is_supported_float_format(&req_fmt) {
            return Err(Error::from(APOERR_FORMAT_NOT_SUPPORTED));
        }

        if let Ok(opp) = poppositeformat.ok() {
            let mut opp_fmt = UNCOMPRESSEDAUDIOFORMAT::default();
            if unsafe { opp.GetUncompressedAudioFormat(&mut opp_fmt) }.is_ok() {
                if !is_supported_float_format(&opp_fmt)
                    || opp_fmt.dwSamplesPerFrame != req_fmt.dwSamplesPerFrame
                    || (opp_fmt.fFramesPerSecond - req_fmt.fFramesPerSecond).abs() > 1.0
                {
                    return Err(Error::from(APOERR_FORMAT_NOT_SUPPORTED));
                }
            }
        }
        Ok(req.clone())
    }

    fn IsOutputFormatSupported(
        &self,
        poppositeformat: Ref<IAudioMediaType>,
        prequestedoutputformat: Ref<IAudioMediaType>,
    ) -> Result<IAudioMediaType> {
        self.IsInputFormatSupported(poppositeformat, prequestedoutputformat)
    }

    fn GetInputChannelCount(&self) -> Result<u32> {
        let st = self.state.lock();
        if !st.locked {
            return Err(Error::from(APOERR_NOT_INITIALIZED));
        }
        Ok(st.channels as u32)
    }
}

impl IAudioProcessingObjectConfiguration_Impl for PrismApo_Impl {
    fn LockForProcess(
        &self,
        u32numinputconnections: u32,
        ppinputconnections: *const *const APO_CONNECTION_DESCRIPTOR,
        u32numoutputconnections: u32,
        ppoutputconnections: *const *const APO_CONNECTION_DESCRIPTOR,
    ) -> Result<()> {
        let mut st = self.state.lock();
        if !st.initialized {
            return Err(Error::from(APOERR_NOT_INITIALIZED));
        }
        if st.locked {
            return Err(Error::from(APOERR_APO_LOCKED));
        }
        if u32numinputconnections != 1 || u32numoutputconnections != 1 {
            return Err(Error::from(APOERR_NUM_CONNECTIONS_INVALID));
        }
        if ppinputconnections.is_null() || ppoutputconnections.is_null() {
            return Err(Error::from(E_POINTER));
        }

        let in_desc = unsafe { &**ppinputconnections };
        let out_desc = unsafe { &**ppoutputconnections };

        let Some(ref in_media) = *in_desc.pFormat else {
            return Err(Error::from(APOERR_FORMAT_NOT_SUPPORTED));
        };
        let Some(ref out_media) = *out_desc.pFormat else {
            return Err(Error::from(APOERR_FORMAT_NOT_SUPPORTED));
        };

        let mut in_fmt = UNCOMPRESSEDAUDIOFORMAT::default();
        let mut out_fmt = UNCOMPRESSEDAUDIOFORMAT::default();
        unsafe {
            in_media.GetUncompressedAudioFormat(&mut in_fmt)?;
            out_media.GetUncompressedAudioFormat(&mut out_fmt)?;
        }

        if !is_supported_float_format(&in_fmt)
            || !is_supported_float_format(&out_fmt)
            || in_fmt.dwSamplesPerFrame != out_fmt.dwSamplesPerFrame
            || (in_fmt.fFramesPerSecond - out_fmt.fFramesPerSecond).abs() > 1.0
        {
            return Err(Error::from(APOERR_FORMAT_NOT_SUPPORTED));
        }

        let sr = in_fmt.fFramesPerSecond.round() as u32;
        let ch = in_fmt.dwSamplesPerFrame as usize;
        st.sample_rate = sr;
        st.channels = ch;
        st.engine.reconfigure_stream(sr, ch);
        st.engine.reset();
        st.locked = true;
        Ok(())
    }

    fn UnlockForProcess(&self) -> Result<()> {
        let mut st = self.state.lock();
        st.locked = false;
        Ok(())
    }
}

impl IAudioProcessingObjectRT_Impl for PrismApo_Impl {
    fn APOProcess(
        &self,
        u32numinputconnections: u32,
        ppinputconnections: *const *const APO_CONNECTION_PROPERTY,
        u32numoutputconnections: u32,
        ppoutputconnections: *mut *mut APO_CONNECTION_PROPERTY,
    ) {
        if u32numinputconnections == 0
            || u32numoutputconnections == 0
            || ppinputconnections.is_null()
            || ppoutputconnections.is_null()
        {
            return;
        }

        let (in_prop, out_prop) = unsafe {
            let inp = *ppinputconnections;
            let outp = *ppoutputconnections;
            if inp.is_null() || outp.is_null() {
                return;
            }
            (&*inp, &mut *outp)
        };

        let valid_frames = in_prop.u32ValidFrameCount as usize;
        if valid_frames == 0 || in_prop.pBuffer == 0 || out_prop.pBuffer == 0 {
            out_prop.u32ValidFrameCount = in_prop.u32ValidFrameCount;
            out_prop.u32BufferFlags = in_prop.u32BufferFlags;
            return;
        }

        // Non-blocking lock so real-time audio never deadlocks on shutdown/reconfigure.
        let Some(mut st) = self.state.try_lock() else {
            out_prop.u32ValidFrameCount = in_prop.u32ValidFrameCount;
            out_prop.u32BufferFlags = in_prop.u32BufferFlags;
            return;
        };

        if !st.locked {
            out_prop.u32ValidFrameCount = in_prop.u32ValidFrameCount;
            out_prop.u32BufferFlags = in_prop.u32BufferFlags;
            return;
        }

        // Apply any pending configuration loaded by the background watcher thread.
        if let Some(mut slot) = self.sync.pending_config.try_lock() {
            if let Some(cfg) = slot.take() {
                st.engine.apply_config(&cfg);
            }
        }

        let channels = st.channels;
        let sample_count = valid_frames * channels;
        let fast_bypass = st
            .telemetry_shm
            .as_ref()
            .is_some_and(|s| s.as_ref().fast_bypass.load(Ordering::Acquire) != 0);

        let is_silent = in_prop.u32BufferFlags == BUFFER_SILENT;
        let in_place = in_prop.pBuffer == out_prop.pBuffer;

        if is_silent {
            let out_slice = unsafe {
                std::slice::from_raw_parts_mut(out_prop.pBuffer as *mut f32, sample_count)
            };
            out_slice.fill(0.0);
            if fast_bypass {
                out_prop.u32ValidFrameCount = in_prop.u32ValidFrameCount;
                out_prop.u32BufferFlags = BUFFER_SILENT;
                return;
            }
        } else if !in_place {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    in_prop.pBuffer as *const f32,
                    out_prop.pBuffer as *mut f32,
                    sample_count,
                );
            }
        }

        let start = Instant::now();
        let sr = st.sample_rate;

        if !fast_bypass {
            let out_slice = unsafe {
                std::slice::from_raw_parts_mut(out_prop.pBuffer as *mut f32, sample_count)
            };
            // Split borrows cleanly so the engine and bridge can cooperate with zero allocations.
            let ApoRuntimeState {
                ref mut engine,
                ref mut bridge,
                ..
            } = *st;
            let mut hook = |planar: &mut [Vec<f64>], frames: usize, rate: u32| {
                bridge.process_planar(planar, frames, rate);
            };
            engine.process_interleaved_in_place(out_slice, valid_frames, Some(&mut hook));
        }

        let elapsed_secs = start.elapsed().as_secs_f32();
        let budget_secs = (valid_frames as f32) / (sr.max(8_000) as f32);
        let cpu_pct = if budget_secs > 0.0 {
            (elapsed_secs / budget_secs) * 100.0
        } else {
            0.0
        };

        if let Some(ref shm) = st.telemetry_shm {
            let t = st.engine.telemetry();
            shm.as_ref().write_telemetry(
                sr,
                channels as u32,
                cpu_pct,
                &t.input_peak_db,
                &t.output_peak_db,
                t.gain_reduction_db,
                &t.spectrum_db,
            );
        }

        out_prop.u32ValidFrameCount = valid_frames as u32;
        out_prop.u32BufferFlags = if in_prop.u32BufferFlags == BUFFER_SILENT && fast_bypass {
            BUFFER_SILENT
        } else {
            BUFFER_VALID
        };
    }

    fn CalcInputFrames(&self, u32outputframecount: u32) -> u32 {
        u32outputframecount
    }

    fn CalcOutputFrames(&self, u32inputframecount: u32) -> u32 {
        u32inputframecount
    }
}

impl IAudioSystemEffects_Impl for PrismApo_Impl {}

impl IAudioSystemEffects2_Impl for PrismApo_Impl {
    fn GetEffectsList(
        &self,
        ppeffectsids: *mut *mut GUID,
        pceffects: *mut u32,
        _event: HANDLE,
    ) -> Result<()> {
        if ppeffectsids.is_null() || pceffects.is_null() {
            return Err(Error::from(E_POINTER));
        }
        unsafe {
            let buf = CoTaskMemAlloc(std::mem::size_of::<GUID>()) as *mut GUID;
            if buf.is_null() {
                return Err(Error::from(E_OUTOFMEMORY));
            }
            buf.write(PRISM_APO_EFFECT_ID);
            *ppeffectsids = buf;
            *pceffects = 1;
        }
        Ok(())
    }
}

#[implement(IClassFactory)]
struct PrismApoClassFactory;

impl IClassFactory_Impl for PrismApoClassFactory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Ref<windows_core::IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut c_void,
    ) -> Result<()> {
        if ppvobject.is_null() || riid.is_null() {
            return Err(Error::from(E_POINTER));
        }
        unsafe {
            *ppvobject = std::ptr::null_mut();
        }
        if punkouter.is_some() {
            return Err(Error::from(CLASS_E_NOAGGREGATION));
        }
        let apo: IAudioProcessingObject = PrismApo::new().into();
        let hr = unsafe { apo.query(riid, ppvobject) };
        hr.ok()
    }

    fn LockServer(&self, flock: BOOL) -> Result<()> {
        if flock.as_bool() {
            DLL_LOCK_COUNT.fetch_add(1, Ordering::SeqCst);
        } else {
            DLL_LOCK_COUNT.fetch_sub(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

fn current_dll_path() -> Option<PathBuf> {
    let raw = DLL_HMODULE.load(Ordering::Acquire);
    let hmod = if raw != 0 {
        Some(HMODULE(raw as *mut c_void))
    } else {
        None
    };
    let mut buf = vec![0u16; 1024];
    let len = unsafe { GetModuleFileNameW(hmod, &mut buf) } as usize;
    if len == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllMain(
    hinst_dll: HMODULE,
    fdw_reason: u32,
    _lpv_reserved: *mut c_void,
) -> BOOL {
    if fdw_reason == DLL_PROCESS_ATTACH {
        DLL_HMODULE.store(hinst_dll.0 as usize, Ordering::Release);
    }
    BOOL(1)
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if rclsid.is_null() || riid.is_null() || ppv.is_null() {
        return E_POINTER;
    }
    unsafe {
        *ppv = std::ptr::null_mut();
        if *rclsid != PRISM_APO_CLSID {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let factory: IClassFactory = PrismApoClassFactory.into();
        factory.query(riid, ppv)
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllCanUnloadNow() -> HRESULT {
    if DLL_INSTANCE_COUNT.load(Ordering::SeqCst) == 0 && DLL_LOCK_COUNT.load(Ordering::SeqCst) == 0
    {
        S_OK
    } else {
        S_FALSE
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllRegisterServer() -> HRESULT {
    let Some(path) = current_dll_path() else {
        return E_INVALIDARG;
    };
    match installer::register_com_server(&path) {
        Ok(()) => S_OK,
        Err(_) => windows::Win32::Foundation::E_ACCESSDENIED,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllUnregisterServer() -> HRESULT {
    match installer::unregister_com_server() {
        Ok(()) => S_OK,
        Err(_) => windows::Win32::Foundation::E_ACCESSDENIED,
    }
}
