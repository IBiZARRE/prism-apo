use base64::Engine as _;
use libloading::Library;
use std::ffi::{c_char, c_void, CStr};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::editor_window::NativeEditorWindow;
use crate::types::{PluginError, PluginParamInfo};

/// Standard VST 2.4 magic `'VstP'`.
const VST_MAGIC: i32 = 0x5673_7450;

// Host -> Plugin opcodes
const EFF_OPEN: i32 = 0;
const EFF_CLOSE: i32 = 1;
const EFF_GET_PARAM_DISPLAY: i32 = 7;
const EFF_GET_PARAM_NAME: i32 = 8;
const EFF_SET_SAMPLE_RATE: i32 = 10;
const EFF_SET_BLOCK_SIZE: i32 = 11;
const EFF_MAINS_CHANGED: i32 = 12;
const EFF_EDIT_GET_RECT: i32 = 13;
const EFF_EDIT_OPEN: i32 = 14;
const EFF_EDIT_CLOSE: i32 = 15;
const EFF_EDIT_IDLE: i32 = 19;
const EFF_GET_CHUNK: i32 = 23;
const EFF_SET_CHUNK: i32 = 24;
const EFF_GET_EFFECT_NAME: i32 = 45;
const EFF_GET_VENDOR_STRING: i32 = 47;

// Plugin -> Host opcodes
const AUDIO_MASTER_VERSION: i32 = 1;
const AUDIO_MASTER_CURRENT_ID: i32 = 2;
const AUDIO_MASTER_GET_SAMPLE_RATE: i32 = 16;
const AUDIO_MASTER_GET_BLOCK_SIZE: i32 = 17;
const AUDIO_MASTER_GET_VENDOR_STRING: i32 = 32;
const AUDIO_MASTER_GET_PRODUCT_STRING: i32 = 33;
const AUDIO_MASTER_GET_VENDOR_VERSION: i32 = 34;
const AUDIO_MASTER_CAN_DO: i32 = 37;
const AUDIO_MASTER_GET_LANGUAGE: i32 = 38;

const EFF_FLAGS_HAS_EDITOR: i32 = 1 << 0;
const EFF_FLAGS_CAN_REPLACING: i32 = 1 << 4;
const EFF_FLAGS_PROGRAM_CHUNKS: i32 = 1 << 5;

static GLOBAL_HOST_SAMPLE_RATE: AtomicU32 = AtomicU32::new(48_000);
static GLOBAL_HOST_BLOCK_SIZE: AtomicU32 = AtomicU32::new(512);

#[repr(C)]
struct ERect {
    top: i16,
    left: i16,
    bottom: i16,
    right: i16,
}

type AudioMasterCallback = unsafe extern "C" fn(
    effect: *mut AEffect,
    opcode: i32,
    index: i32,
    value: isize,
    ptr: *mut c_void,
    opt: f32,
) -> isize;

type DispatcherProc = unsafe extern "C" fn(
    effect: *mut AEffect,
    opcode: i32,
    index: i32,
    value: isize,
    ptr: *mut c_void,
    opt: f32,
) -> isize;

type ProcessProc = unsafe extern "C" fn(
    effect: *mut AEffect,
    inputs: *mut *mut f32,
    outputs: *mut *mut f32,
    sample_frames: i32,
);

type SetParameterProc = unsafe extern "C" fn(effect: *mut AEffect, index: i32, value: f32);
type GetParameterProc = unsafe extern "C" fn(effect: *mut AEffect, index: i32) -> f32;
type VstPluginMain = unsafe extern "C" fn(callback: AudioMasterCallback) -> *mut AEffect;

#[repr(C)]
struct AEffect {
    magic: i32,
    dispatcher: Option<DispatcherProc>,
    process: Option<ProcessProc>,
    set_parameter: Option<SetParameterProc>,
    get_parameter: Option<GetParameterProc>,
    num_programs: i32,
    num_params: i32,
    num_inputs: i32,
    num_outputs: i32,
    flags: i32,
    reserved1: isize,
    reserved2: isize,
    initial_delay: i32,
    real_qualities: i32,
    off_qualities: i32,
    io_ratio: f32,
    object: *mut c_void,
    user: *mut c_void,
    unique_id: i32,
    version: i32,
    process_replacing: Option<ProcessProc>,
    process_double_replacing: *mut c_void,
    future: [u8; 56],
}

unsafe extern "C" fn host_callback(
    effect: *mut AEffect,
    opcode: i32,
    _index: i32,
    _value: isize,
    ptr: *mut c_void,
    _opt: f32,
) -> isize {
    match opcode {
        AUDIO_MASTER_VERSION => 2400,
        AUDIO_MASTER_CURRENT_ID => {
            if !effect.is_null() {
                unsafe { (*effect).unique_id as isize }
            } else {
                0
            }
        }
        AUDIO_MASTER_GET_SAMPLE_RATE => GLOBAL_HOST_SAMPLE_RATE.load(Ordering::Relaxed) as isize,
        AUDIO_MASTER_GET_BLOCK_SIZE => GLOBAL_HOST_BLOCK_SIZE.load(Ordering::Relaxed) as isize,
        AUDIO_MASTER_GET_VENDOR_STRING | AUDIO_MASTER_GET_PRODUCT_STRING => {
            if !ptr.is_null() {
                let text = b"PrismAPO\0";
                unsafe {
                    std::ptr::copy_nonoverlapping(text.as_ptr(), ptr as *mut u8, text.len());
                }
            }
            1
        }
        AUDIO_MASTER_GET_VENDOR_VERSION => 1000,
        AUDIO_MASTER_GET_LANGUAGE => 1, // kVstLangEnglish
        AUDIO_MASTER_CAN_DO => {
            if !ptr.is_null() {
                let s = unsafe { CStr::from_ptr(ptr as *const c_char) }.to_string_lossy();
                if matches!(
                    s.as_ref(),
                    "supplyIdle" | "sizeWindow" | "sendVstEvents" | "receiveVstEvents"
                ) {
                    return 1;
                }
            }
            0
        }
        _ => 0,
    }
}

/// Live 64-bit VST 2.4 plugin host instance (supports Cockos ReaPlugs and standard x64 VST2 DLLs).
pub struct Vst2Instance {
    _library: Library,
    effect: *mut AEffect,
    name: String,
    vendor: String,
    sample_rate: f32,
    block_size: usize,
    in_scratch: Vec<Vec<f32>>,
    out_scratch: Vec<Vec<f32>>,
    in_ptrs: Vec<*mut f32>,
    out_ptrs: Vec<*mut f32>,
    editor_window: Option<NativeEditorWindow>,
}

// SAFETY: Access to `Vst2Instance` is serialized by the owning `PluginRack` mutex.
unsafe impl Send for Vst2Instance {}

impl Vst2Instance {
    pub fn load(path: &Path, sample_rate: u32, block_size: usize) -> Result<Self, PluginError> {
        if !path.exists() {
            return Err(PluginError::NotFound(path.to_path_buf()));
        }

        GLOBAL_HOST_SAMPLE_RATE.store(sample_rate.max(8_000), Ordering::Relaxed);
        GLOBAL_HOST_BLOCK_SIZE.store(block_size.clamp(64, 4096) as u32, Ordering::Relaxed);

        let library = unsafe { Library::new(path) }
            .map_err(|e| PluginError::LibraryLoad(format!("{}: {e}", path.display())))?;

        let entry: VstPluginMain = unsafe {
            if let Ok(sym) = library.get::<VstPluginMain>(b"VSTPluginMain\0") {
                *sym
            } else if let Ok(sym) = library.get::<VstPluginMain>(b"main\0") {
                *sym
            } else {
                return Err(PluginError::Unsupported(
                    "DLL does not export VSTPluginMain or main".into(),
                ));
            }
        };

        let effect = unsafe { entry(host_callback) };
        if effect.is_null() {
            return Err(PluginError::InitFailed("VSTPluginMain returned null".into()));
        }

        let (magic, num_in, num_out) = unsafe {
            let e = &*effect;
            (e.magic, e.num_inputs.max(0) as usize, e.num_outputs.max(0) as usize)
        };
        if magic != VST_MAGIC {
            return Err(PluginError::Unsupported(format!(
                "Invalid VST2 magic 0x{magic:08X}"
            )));
        }

        let mut inst = Self {
            _library: library,
            effect,
            name: path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("VST2 Plugin")
                .to_string(),
            vendor: "VST2".to_string(),
            sample_rate: sample_rate.max(8_000) as f32,
            block_size: block_size.clamp(64, 4096),
            in_scratch: vec![vec![0.0; block_size.max(512)]; num_in.max(2)],
            out_scratch: vec![vec![0.0; block_size.max(512)]; num_out.max(2)],
            in_ptrs: vec![std::ptr::null_mut(); num_in.max(2)],
            out_ptrs: vec![std::ptr::null_mut(); num_out.max(2)],
            editor_window: None,
        };

        inst.dispatch(EFF_OPEN, 0, 0, std::ptr::null_mut(), 0.0);
        inst.dispatch(EFF_SET_SAMPLE_RATE, 0, 0, std::ptr::null_mut(), inst.sample_rate);
        inst.dispatch(EFF_SET_BLOCK_SIZE, 0, inst.block_size as isize, std::ptr::null_mut(), 0.0);
        inst.dispatch(EFF_MAINS_CHANGED, 0, 1, std::ptr::null_mut(), 0.0);

        if let Some(n) = inst.query_string(EFF_GET_EFFECT_NAME, 0) {
            if !n.is_empty() {
                inst.name = n;
            }
        }
        if let Some(v) = inst.query_string(EFF_GET_VENDOR_STRING, 0) {
            if !v.is_empty() {
                inst.vendor = v;
            }
        }

        Ok(inst)
    }

    fn dispatch(&self, opcode: i32, index: i32, value: isize, ptr: *mut c_void, opt: f32) -> isize {
        unsafe {
            if let Some(func) = (*self.effect).dispatcher {
                func(self.effect, opcode, index, value, ptr, opt)
            } else {
                0
            }
        }
    }

    fn query_string(&self, opcode: i32, index: i32) -> Option<String> {
        let mut buf = [0u8; 128];
        self.dispatch(opcode, index, 0, buf.as_mut_ptr() as *mut c_void, 0.0);
        let nul_pos = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let text = String::from_utf8_lossy(&buf[..nul_pos]).trim().to_string();
        if text.is_empty() { None } else { Some(text) }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn vendor(&self) -> &str {
        &self.vendor
    }

    pub fn has_editor(&self) -> bool {
        unsafe { ((*self.effect).flags & EFF_FLAGS_HAS_EDITOR) != 0 }
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32, block_size: usize) {
        let sr = sample_rate.max(8_000) as f32;
        if (self.sample_rate - sr).abs() < 1.0 && self.block_size >= block_size {
            return;
        }
        self.sample_rate = sr;
        self.block_size = block_size.max(self.block_size);
        GLOBAL_HOST_SAMPLE_RATE.store(sample_rate.max(8_000), Ordering::Relaxed);
        GLOBAL_HOST_BLOCK_SIZE.store(self.block_size as u32, Ordering::Relaxed);

        self.dispatch(EFF_MAINS_CHANGED, 0, 0, std::ptr::null_mut(), 0.0);
        self.dispatch(EFF_SET_SAMPLE_RATE, 0, 0, std::ptr::null_mut(), sr);
        self.dispatch(EFF_SET_BLOCK_SIZE, 0, self.block_size as isize, std::ptr::null_mut(), 0.0);
        self.dispatch(EFF_MAINS_CHANGED, 0, 1, std::ptr::null_mut(), 0.0);
    }

    pub fn parameters(&self) -> Vec<PluginParamInfo> {
        let count = unsafe { (*self.effect).num_params.clamp(0, 256) };
        let mut list = Vec::with_capacity(count as usize);
        for i in 0..count {
            let name = self
                .query_string(EFF_GET_PARAM_NAME, i)
                .unwrap_or_else(|| format!("Param {i}"));
            let display_value = self
                .query_string(EFF_GET_PARAM_DISPLAY, i)
                .unwrap_or_default();
            let value = self.get_parameter(i as u32);
            list.push(PluginParamInfo {
                id: i as u32,
                name,
                display_value,
                value,
                default_value: value,
            });
        }
        list
    }

    pub fn get_parameter(&self, id: u32) -> f32 {
        unsafe {
            if let Some(getter) = (*self.effect).get_parameter {
                getter(self.effect, id as i32).clamp(0.0, 1.0)
            } else {
                0.0
            }
        }
    }

    pub fn set_parameter(&mut self, id: u32, value: f32) {
        unsafe {
            if let Some(setter) = (*self.effect).set_parameter {
                setter(self.effect, id as i32, value.clamp(0.0, 1.0));
            }
        }
    }

    /// Capture opaque VST2 bank/program chunk (used by ReaEQ/ReaComp/ReaFir to store all bands/curves).
    pub fn save_state_b64(&self) -> Option<String> {
        let uses_chunks = unsafe { ((*self.effect).flags & EFF_FLAGS_PROGRAM_CHUNKS) != 0 };
        if !uses_chunks {
            return None;
        }
        let mut data_ptr: *mut c_void = std::ptr::null_mut();
        let len = self.dispatch(
            EFF_GET_CHUNK,
            0,
            0,
            (&mut data_ptr as *mut *mut c_void) as *mut c_void,
            0.0,
        );
        if len > 0 && !data_ptr.is_null() {
            let slice = unsafe { std::slice::from_raw_parts(data_ptr as *const u8, len as usize) };
            Some(base64::engine::general_purpose::STANDARD.encode(slice))
        } else {
            None
        }
    }

    pub fn restore_state_b64(&mut self, b64: &str) -> bool {
        let Ok(mut bytes) = base64::engine::general_purpose::STANDARD.decode(b64) else {
            return false;
        };
        if bytes.is_empty() {
            return false;
        }
        self.dispatch(
            EFF_SET_CHUNK,
            0,
            bytes.len() as isize,
            bytes.as_mut_ptr() as *mut c_void,
            0.0,
        );
        true
    }

    /// Open the plugin's native Win32 editor UI (e.g., ReaEQ / ReaComp / ReaFir window).
    pub fn open_editor(&mut self) -> Result<(), PluginError> {
        if !self.has_editor() {
            return Err(PluginError::EditorUnavailable(format!(
                "{} has no native editor UI",
                self.name
            )));
        }
        if let Some(ref wnd) = self.editor_window {
            if wnd.is_visible() {
                return Ok(());
            }
            self.close_editor();
        }

        let mut rect_ptr: *mut ERect = std::ptr::null_mut();
        self.dispatch(
            EFF_EDIT_GET_RECT,
            0,
            0,
            (&mut rect_ptr as *mut *mut ERect) as *mut c_void,
            0.0,
        );
        let (w, h) = if !rect_ptr.is_null() {
            unsafe {
                let r = &*rect_ptr;
                ((r.right - r.left) as i32, (r.bottom - r.top) as i32)
            }
        } else {
            (720, 480)
        };

        let title = format!("{} — PrismAPO VST2", self.name);
        let window = NativeEditorWindow::create(&title, w, h)?;
        self.dispatch(EFF_EDIT_OPEN, 0, 0, window.raw_hwnd(), 0.0);

        // Some plugins (including ReaPlugs) only report their final rect after effEditOpen.
        let mut rect_ptr2: *mut ERect = std::ptr::null_mut();
        self.dispatch(
            EFF_EDIT_GET_RECT,
            0,
            0,
            (&mut rect_ptr2 as *mut *mut ERect) as *mut c_void,
            0.0,
        );
        if !rect_ptr2.is_null() {
            unsafe {
                let r = &*rect_ptr2;
                window.resize((r.right - r.left) as i32, (r.bottom - r.top) as i32);
            }
        }

        self.editor_window = Some(window);
        Ok(())
    }

    pub fn poll_editor_idle(&mut self) {
        if let Some(ref wnd) = self.editor_window {
            if wnd.is_visible() {
                self.dispatch(EFF_EDIT_IDLE, 0, 0, std::ptr::null_mut(), 0.0);
            } else {
                self.close_editor();
            }
        }
    }

    pub fn close_editor(&mut self) {
        if self.editor_window.is_some() {
            self.dispatch(EFF_EDIT_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
            self.editor_window = None;
        }
    }

    pub fn process_planar(&mut self, channels: &mut [Vec<f64>], num_frames: usize, wet_mix: f32) {
        if num_frames == 0 || channels.is_empty() {
            return;
        }
        let (num_in, num_out, can_replacing, proc_fn) = unsafe {
            let e = &*self.effect;
            (
                e.num_inputs.max(0) as usize,
                e.num_outputs.max(0) as usize,
                (e.flags & EFF_FLAGS_CAN_REPLACING) != 0,
                e.process_replacing.or(e.process),
            )
        };
        let Some(process_fn) = proc_fn else {
            return;
        };
        if num_in == 0 || num_out == 0 {
            return;
        }

        if self.in_scratch.len() < num_in {
            self.in_scratch.resize(num_in, vec![0.0; num_frames]);
        }
        if self.out_scratch.len() < num_out {
            self.out_scratch.resize(num_out, vec![0.0; num_frames]);
        }
        for buf in &mut self.in_scratch[..num_in] {
            if buf.len() < num_frames {
                buf.resize(num_frames, 0.0);
            }
        }
        for buf in &mut self.out_scratch[..num_out] {
            if buf.len() < num_frames {
                buf.resize(num_frames, 0.0);
            }
            buf[..num_frames].fill(0.0);
        }

        let copy_in = channels.len().min(num_in);
        for c in 0..copy_in {
            for i in 0..num_frames {
                self.in_scratch[c][i] = channels[c][i] as f32;
            }
        }
        for c in copy_in..num_in {
            self.in_scratch[c][..num_frames].fill(0.0);
        }

        self.in_ptrs.clear();
        for c in 0..num_in {
            self.in_ptrs.push(self.in_scratch[c].as_mut_ptr());
        }
        self.out_ptrs.clear();
        for c in 0..num_out {
            self.out_ptrs.push(self.out_scratch[c].as_mut_ptr());
        }

        let _ = can_replacing;
        unsafe {
            process_fn(
                self.effect,
                self.in_ptrs.as_mut_ptr(),
                self.out_ptrs.as_mut_ptr(),
                num_frames as i32,
            );
        }

        let wet = f64::from(wet_mix.clamp(0.0, 1.0));
        let dry = 1.0 - wet;
        let copy_out = channels.len().min(num_out);
        for c in 0..copy_out {
            for i in 0..num_frames {
                let y = f64::from(self.out_scratch[c][i]);
                if y.is_finite() {
                    channels[c][i] = channels[c][i] * dry + y * wet;
                }
            }
        }
    }
}

impl Drop for Vst2Instance {
    fn drop(&mut self) {
        self.close_editor();
        self.dispatch(EFF_MAINS_CHANGED, 0, 0, std::ptr::null_mut(), 0.0);
        self.dispatch(EFF_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
    }
}
