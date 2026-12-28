use base64::Engine as _;
use libloading::Library;
use parking_lot::Mutex;
use std::ffi::{c_char, c_void, CStr};
use std::path::Path;
use vst3::Steinberg::Vst::{
    AudioBusBuffers, AudioBusBuffers__type0, BusDirections_, IAudioProcessor,
    IAudioProcessorTrait, IComponent, IComponentTrait, IConnectionPoint, IConnectionPointTrait,
    IEditController, IEditControllerTrait, IHostApplication, IHostApplicationTrait,
    MediaTypes_, ParameterInfo, ProcessData, ProcessModes_, ProcessSetup, String128,
    SymbolicSampleSizes_,
};
use vst3::Steinberg::{
    int32, int64, kNotImplemented, kResultFalse, kResultOk, tresult, IBStream, IBStreamTrait,
    IPlugView, IPlugViewTrait, IPluginBaseTrait, IPluginFactory, IPluginFactoryTrait, PClassInfo,
    PFactoryInfo, TUID, ViewRect,
};
use vst3::{Class, ComPtr, ComWrapper, Interface};

use crate::editor_window::NativeEditorWindow;
use crate::scanner::resolve_vst3_binary;
use crate::types::{PluginError, PluginParamInfo};

/// Minimal VST3 `IHostApplication` COM object passed to `IPluginBase::initialize`.
struct PrismHostApp;

impl Class for PrismHostApp {
    type Interfaces = (IHostApplication,);
}

impl IHostApplicationTrait for PrismHostApp {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        if name.is_null() {
            return kResultFalse;
        }
        let text: Vec<u16> = "PrismAPO\0".encode_utf16().collect();
        unsafe {
            let dst = &mut *name;
            dst.fill(0);
            for (i, &ch) in text.iter().enumerate().take(dst.len()) {
                dst[i] = ch;
            }
        }
        kResultOk
    }

    unsafe fn createInstance(
        &self,
        _cid: *mut TUID,
        _iid: *mut TUID,
        obj: *mut *mut c_void,
    ) -> tresult {
        if !obj.is_null() {
            unsafe {
                *obj = std::ptr::null_mut();
            }
        }
        kNotImplemented
    }
}

/// In-memory `IBStream` COM object for serializing/deserializing VST3 component & controller states.
struct MemoryBStream {
    data: Mutex<(Vec<u8>, usize)>,
}

impl MemoryBStream {
    fn new(initial: Vec<u8>) -> ComWrapper<Self> {
        ComWrapper::new(Self {
            data: Mutex::new((initial, 0)),
        })
    }

    fn take_bytes(&self) -> Vec<u8> {
        self.data.lock().0.clone()
    }
}

impl Class for MemoryBStream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for MemoryBStream {
    unsafe fn read(&self, buffer: *mut c_void, num_bytes: int32, num_bytes_read: *mut int32) -> tresult {
        if buffer.is_null() || num_bytes < 0 {
            return kResultFalse;
        }
        let mut guard = self.data.lock();
        let (ref vec, ref mut pos) = *guard;
        let avail = vec.len().saturating_sub(*pos);
        let to_read = (num_bytes as usize).min(avail);
        if to_read > 0 {
            unsafe {
                std::ptr::copy_nonoverlapping(vec[*pos..].as_ptr(), buffer as *mut u8, to_read);
            }
            *pos += to_read;
        }
        if !num_bytes_read.is_null() {
            unsafe {
                *num_bytes_read = to_read as int32;
            }
        }
        kResultOk
    }

    unsafe fn write(
        &self,
        buffer: *mut c_void,
        num_bytes: int32,
        num_bytes_written: *mut int32,
    ) -> tresult {
        if buffer.is_null() || num_bytes < 0 {
            return kResultFalse;
        }
        let n = num_bytes as usize;
        let src = unsafe { std::slice::from_raw_parts(buffer as *const u8, n) };
        let mut guard = self.data.lock();
        let (ref mut vec, ref mut pos) = *guard;
        let end = *pos + n;
        if end > vec.len() {
            vec.resize(end, 0);
        }
        vec[*pos..end].copy_from_slice(src);
        *pos = end;
        if !num_bytes_written.is_null() {
            unsafe {
                *num_bytes_written = num_bytes;
            }
        }
        kResultOk
    }

    unsafe fn seek(&self, pos: int64, mode: int32, result: *mut int64) -> tresult {
        let mut guard = self.data.lock();
        let len = guard.0.len() as i64;
        let cur = guard.1 as i64;
        let new_pos = match mode {
            0 => pos,       // kIBSeekSet
            1 => cur + pos, // kIBSeekCur
            2 => len + pos, // kIBSeekEnd
            _ => return kResultFalse,
        }
        .clamp(0, len);
        guard.1 = new_pos as usize;
        if !result.is_null() {
            unsafe {
                *result = new_pos;
            }
        }
        kResultOk
    }

    unsafe fn tell(&self, pos: *mut int64) -> tresult {
        if !pos.is_null() {
            unsafe {
                *pos = self.data.lock().1 as int64;
            }
        }
        kResultOk
    }
}

type GetPluginFactoryProc = unsafe extern "system" fn() -> *mut c_void;
type InitDllProc = unsafe extern "system" fn() -> bool;
type ExitDllProc = unsafe extern "system" fn() -> bool;

/// Native VST3 plugin host instance using the open-source MIT Steinberg VST3 ABI (`vst3` crate).
pub struct Vst3Instance {
    _library: Library,
    _host_app: ComWrapper<PrismHostApp>,
    _factory: ComPtr<IPluginFactory>,
    component: ComPtr<IComponent>,
    processor: ComPtr<IAudioProcessor>,
    controller: Option<ComPtr<IEditController>>,
    separate_controller: bool,
    plug_view: Option<ComPtr<IPlugView>>,
    editor_window: Option<NativeEditorWindow>,
    name: String,
    vendor: String,
    sample_rate: f64,
    block_size: usize,
    in_scratch: Vec<Vec<f32>>,
    out_scratch: Vec<Vec<f32>>,
    in_ptrs: Vec<*mut f32>,
    out_ptrs: Vec<*mut f32>,
}

// SAFETY: Access to `Vst3Instance` is serialized by the owning `PluginRack` mutex.
unsafe impl Send for Vst3Instance {}

impl Vst3Instance {
    pub fn load(path: &Path, sample_rate: u32, block_size: usize) -> Result<Self, PluginError> {
        let binary_path = resolve_vst3_binary(path)
            .ok_or_else(|| PluginError::NotFound(path.to_path_buf()))?;

        let library = unsafe { Library::new(&binary_path) }
            .map_err(|e| PluginError::LibraryLoad(format!("{}: {e}", binary_path.display())))?;

        unsafe {
            if let Ok(init_fn) = library.get::<InitDllProc>(b"InitDll\0") {
                let _ = init_fn();
            }
        }

        let factory_raw = unsafe {
            let get_factory = library
                .get::<GetPluginFactoryProc>(b"GetPluginFactory\0")
                .map_err(|_| {
                    PluginError::Unsupported("VST3 binary missing GetPluginFactory export".into())
                })?;
            get_factory()
        };
        let factory = unsafe { ComPtr::<IPluginFactory>::from_raw(factory_raw as *mut _) }
            .ok_or_else(|| PluginError::InitFailed("GetPluginFactory returned null".into()))?;

        let vendor = unsafe {
            let mut fi: PFactoryInfo = std::mem::zeroed();
            if factory.getFactoryInfo(&mut fi) == kResultOk {
                c_char_array_to_string(&fi.vendor)
            } else {
                "VST3".to_string()
            }
        };

        // Find first Audio Module Class in the VST3 factory.
        let class_count = unsafe { factory.countClasses() };
        let mut chosen_cid: Option<TUID> = None;
        let mut plugin_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("VST3 Plugin")
            .to_string();

        for i in 0..class_count {
            let mut info: PClassInfo = unsafe { std::mem::zeroed() };
            if unsafe { factory.getClassInfo(i, &mut info) } == kResultOk {
                let cat = c_char_array_to_string(&info.category);
                if cat == "Audio Module Class" {
                    chosen_cid = Some(info.cid);
                    let n = c_char_array_to_string(&info.name);
                    if !n.is_empty() {
                        plugin_name = n;
                    }
                    break;
                }
            }
        }

        let cid = chosen_cid.ok_or_else(|| {
            PluginError::Unsupported("VST3 contains no Audio Module Class".into())
        })?;

        let mut comp_raw: *mut c_void = std::ptr::null_mut();
        let hr = unsafe {
            factory.createInstance(
                cid.as_ptr(),
                IComponent::IID.as_ptr() as *const c_char,
                &mut comp_raw,
            )
        };
        let component = if hr == kResultOk {
            unsafe { ComPtr::<IComponent>::from_raw(comp_raw as *mut _) }
        } else {
            None
        }
        .ok_or_else(|| PluginError::InitFailed("Failed to instantiate VST3 IComponent".into()))?;

        let host_app = ComWrapper::new(PrismHostApp);
        let host_unk = host_app
            .to_com_ptr::<IHostApplication>()
            .ok_or_else(|| PluginError::InitFailed("Failed to create IHostApplication".into()))?;

        if unsafe { component.initialize(host_unk.as_ptr() as *mut _) } != kResultOk {
            return Err(PluginError::InitFailed("IComponent::initialize failed".into()));
        }

        let processor = component
            .cast::<IAudioProcessor>()
            .ok_or_else(|| PluginError::InitFailed("VST3 component lacks IAudioProcessor".into()))?;

        // Resolve IEditController (either single-component cast or separate class ID).
        let mut separate_controller = false;
        let controller = if let Some(ctrl) = component.cast::<IEditController>() {
            Some(ctrl)
        } else {
            let mut ctrl_cid: TUID = [0; 16];
            if unsafe { component.getControllerClassId(&mut ctrl_cid) } == kResultOk {
                let mut ctrl_raw: *mut c_void = std::ptr::null_mut();
                if unsafe {
                    factory.createInstance(
                        ctrl_cid.as_ptr(),
                        IEditController::IID.as_ptr() as *const c_char,
                        &mut ctrl_raw,
                    )
                } == kResultOk
                {
                    if let Some(ctrl) = unsafe { ComPtr::<IEditController>::from_raw(ctrl_raw as *mut _) }
                    {
                        if unsafe { ctrl.initialize(host_unk.as_ptr() as *mut _) } == kResultOk {
                            separate_controller = true;
                            // Connect component <-> controller if both support IConnectionPoint.
                            if let (Some(cp_comp), Some(cp_ctrl)) = (
                                component.cast::<IConnectionPoint>(),
                                ctrl.cast::<IConnectionPoint>(),
                            ) {
                                unsafe {
                                    let _ = cp_comp.connect(cp_ctrl.as_ptr());
                                    let _ = cp_ctrl.connect(cp_comp.as_ptr());
                                }
                            }
                            Some(ctrl)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        };

        let sr = f64::from(sample_rate.max(8_000));
        let blk = block_size.clamp(64, 4096);

        unsafe {
            let _ = component.activateBus(
                MediaTypes_::kAudio as i32,
                BusDirections_::kInput as i32,
                0,
                1,
            );
            let _ = component.activateBus(
                MediaTypes_::kAudio as i32,
                BusDirections_::kOutput as i32,
                0,
                1,
            );
            let mut setup = ProcessSetup {
                processMode: ProcessModes_::kRealtime as i32,
                symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
                maxSamplesPerBlock: blk as i32,
                sampleRate: sr,
            };
            let _ = processor.setupProcessing(&mut setup);
            let _ = component.setActive(1);
            let _ = processor.setProcessing(1);
        }

        Ok(Self {
            _library: library,
            _host_app: host_app,
            _factory: factory,
            component,
            processor,
            controller,
            separate_controller,
            plug_view: None,
            editor_window: None,
            name: plugin_name,
            vendor,
            sample_rate: sr,
            block_size: blk,
            in_scratch: vec![vec![0.0; blk]; 2],
            out_scratch: vec![vec![0.0; blk]; 2],
            in_ptrs: vec![std::ptr::null_mut(); 2],
            out_ptrs: vec![std::ptr::null_mut(); 2],
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn vendor(&self) -> &str {
        &self.vendor
    }

    pub fn has_editor(&self) -> bool {
        self.controller.is_some()
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32, block_size: usize) {
        let sr = f64::from(sample_rate.max(8_000));
        if (self.sample_rate - sr).abs() < 1.0 && self.block_size >= block_size {
            return;
        }
        self.sample_rate = sr;
        self.block_size = block_size.max(self.block_size);
        unsafe {
            let _ = self.processor.setProcessing(0);
            let _ = self.component.setActive(0);
            let mut setup = ProcessSetup {
                processMode: ProcessModes_::kRealtime as i32,
                symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
                maxSamplesPerBlock: self.block_size as i32,
                sampleRate: sr,
            };
            let _ = self.processor.setupProcessing(&mut setup);
            let _ = self.component.setActive(1);
            let _ = self.processor.setProcessing(1);
        }
    }

    pub fn parameters(&self) -> Vec<PluginParamInfo> {
        let Some(ref ctrl) = self.controller else {
            return Vec::new();
        };
        let count = unsafe { ctrl.getParameterCount() }.clamp(0, 256);
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count {
            let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
            if unsafe { ctrl.getParameterInfo(i, &mut info) } == kResultOk {
                let value = unsafe { ctrl.getParamNormalized(info.id) } as f32;
                let mut disp: String128 = [0; 128];
                let display_value = if unsafe {
                    ctrl.getParamStringByValue(info.id, f64::from(value), &mut disp)
                } == kResultOk
                {
                    utf16_array_to_string(&disp)
                } else {
                    format!("{:.2}", value)
                };
                out.push(PluginParamInfo {
                    id: info.id,
                    name: utf16_array_to_string(&info.title),
                    display_value,
                    value: value.clamp(0.0, 1.0),
                    default_value: info.defaultNormalizedValue as f32,
                });
            }
        }
        out
    }

    pub fn set_parameter(&mut self, id: u32, value: f32) {
        if let Some(ref ctrl) = self.controller {
            unsafe {
                let _ = ctrl.setParamNormalized(id, f64::from(value.clamp(0.0, 1.0)));
            }
        }
    }

    pub fn save_state_b64(&self) -> Option<String> {
        let stream = MemoryBStream::new(Vec::new());
        let ptr = stream.to_com_ptr::<IBStream>()?;
        let hr = unsafe { self.component.getState(ptr.as_ptr()) };
        if hr == kResultOk {
            let bytes = stream.take_bytes();
            if !bytes.is_empty() {
                return Some(base64::engine::general_purpose::STANDARD.encode(&bytes));
            }
        }
        None
    }

    pub fn restore_state_b64(&mut self, b64: &str) -> bool {
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) else {
            return false;
        };
        let stream = MemoryBStream::new(bytes.clone());
        let Some(ptr) = stream.to_com_ptr::<IBStream>() else {
            return false;
        };
        let ok = unsafe { self.component.setState(ptr.as_ptr()) } == kResultOk;
        if ok {
            if let Some(ref ctrl) = self.controller {
                let ctrl_stream = MemoryBStream::new(bytes);
                if let Some(cptr) = ctrl_stream.to_com_ptr::<IBStream>() {
                    unsafe {
                        let _ = ctrl.setComponentState(cptr.as_ptr());
                    }
                }
            }
        }
        ok
    }

    pub fn open_editor(&mut self) -> Result<(), PluginError> {
        let Some(ctrl) = self.controller.clone() else {
            return Err(PluginError::EditorUnavailable(
                "VST3 plugin has no IEditController".into(),
            ));
        };
        if let Some(ref wnd) = self.editor_window {
            if wnd.is_visible() {
                return Ok(());
            }
            self.close_editor();
        }

        let view_raw = unsafe { ctrl.createView(b"editor\0".as_ptr() as *const c_char) };
        let view = unsafe { ComPtr::<IPlugView>::from_raw(view_raw) }.ok_or_else(|| {
            PluginError::EditorUnavailable(format!("{} returned no IPlugView", self.name))
        })?;

        let mut rect = ViewRect {
            left: 0,
            top: 0,
            right: 800,
            bottom: 520,
        };
        unsafe {
            let _ = view.getSize(&mut rect);
        }
        let w = (rect.right - rect.left).max(320);
        let h = (rect.bottom - rect.top).max(200);
        let title = format!("{} — PrismAPO VST3", self.name);
        let window = NativeEditorWindow::create(&title, w, h)?;

        let attach_res = unsafe { view.attached(window.raw_hwnd(), b"HWND\0".as_ptr() as *const c_char) };
        if attach_res != kResultOk {
            return Err(PluginError::EditorUnavailable(
                "IPlugView::attached(HWND) failed".into(),
            ));
        }

        self.plug_view = Some(view);
        self.editor_window = Some(window);
        Ok(())
    }

    pub fn poll_editor_idle(&mut self) {
        if let Some(ref wnd) = self.editor_window {
            if !wnd.is_visible() {
                self.close_editor();
            }
        }
    }

    pub fn close_editor(&mut self) {
        if let Some(view) = self.plug_view.take() {
            unsafe {
                let _ = view.removed();
            }
        }
        self.editor_window = None;
    }

    pub fn process_planar(&mut self, channels: &mut [Vec<f64>], num_frames: usize, wet_mix: f32) {
        if num_frames == 0 || channels.is_empty() {
            return;
        }
        let ch = channels.len().min(2);
        for c in 0..2 {
            if self.in_scratch[c].len() < num_frames {
                self.in_scratch[c].resize(num_frames, 0.0);
                self.out_scratch[c].resize(num_frames, 0.0);
            }
            if c < ch {
                for i in 0..num_frames {
                    self.in_scratch[c][i] = channels[c][i] as f32;
                }
            } else {
                self.in_scratch[c][..num_frames].fill(0.0);
            }
            self.out_scratch[c][..num_frames].fill(0.0);
        }

        self.in_ptrs[0] = self.in_scratch[0].as_mut_ptr();
        self.in_ptrs[1] = self.in_scratch[1].as_mut_ptr();
        self.out_ptrs[0] = self.out_scratch[0].as_mut_ptr();
        self.out_ptrs[1] = self.out_scratch[1].as_mut_ptr();

        let mut in_bus = AudioBusBuffers {
            numChannels: 2,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 {
                channelBuffers32: self.in_ptrs.as_mut_ptr(),
            },
        };
        let mut out_bus = AudioBusBuffers {
            numChannels: 2,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 {
                channelBuffers32: self.out_ptrs.as_mut_ptr(),
            },
        };

        let mut data = ProcessData {
            processMode: ProcessModes_::kRealtime as i32,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            numSamples: num_frames as i32,
            numInputs: 1,
            numOutputs: 1,
            inputs: &mut in_bus,
            outputs: &mut out_bus,
            inputParameterChanges: std::ptr::null_mut(),
            outputParameterChanges: std::ptr::null_mut(),
            inputEvents: std::ptr::null_mut(),
            outputEvents: std::ptr::null_mut(),
            processContext: std::ptr::null_mut(),
        };

        let hr = unsafe { self.processor.process(&mut data) };
        if hr != kResultOk {
            return;
        }

        let wet = f64::from(wet_mix.clamp(0.0, 1.0));
        let dry = 1.0 - wet;
        for c in 0..ch {
            for i in 0..num_frames {
                let y = f64::from(self.out_scratch[c][i]);
                if y.is_finite() {
                    channels[c][i] = channels[c][i] * dry + y * wet;
                }
            }
        }
    }
}

impl Drop for Vst3Instance {
    fn drop(&mut self) {
        self.close_editor();
        unsafe {
            let _ = self.processor.setProcessing(0);
            let _ = self.component.setActive(0);
            if self.separate_controller {
                if let Some(ref ctrl) = self.controller {
                    let _ = ctrl.terminate();
                }
            }
            let _ = self.component.terminate();
            if let Ok(exit_fn) = self._library.get::<ExitDllProc>(b"ExitDll\0") {
                let _ = exit_fn();
            }
        }
    }
}

fn c_char_array_to_string(arr: &[c_char]) -> String {
    let bytes: Vec<u8> = arr
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    if let Ok(cs) = CStr::from_bytes_with_nul(&[bytes.as_slice(), &[0]].concat()) {
        cs.to_string_lossy().trim().to_string()
    } else {
        String::from_utf8_lossy(&bytes).trim().to_string()
    }
}

fn utf16_array_to_string(arr: &[u16]) -> String {
    let len = arr.iter().position(|&c| c == 0).unwrap_or(arr.len());
    String::from_utf16_lossy(&arr[..len]).trim().to_string()
}
