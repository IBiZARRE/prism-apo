use parking_lot::Mutex;
use prism_core::{PluginFormat, PluginRackConfig, PluginSlotConfig};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use uuid::Uuid;

use crate::types::{PluginError, PluginParamInfo, PluginStatus};
use crate::vst2::Vst2Instance;
use crate::vst3_host::Vst3Instance;

enum LiveInstance {
    Vst2(Vst2Instance),
    Vst3(Vst3Instance),
}

pub struct LoadedPluginSlot {
    pub id: Uuid,
    pub config: PluginSlotConfig,
    pub status: PluginStatus,
    instance: Option<LiveInstance>,
}

impl LoadedPluginSlot {
    pub fn load(config: PluginSlotConfig, sample_rate: u32, block_size: usize) -> Self {
        let id = config.id;
        let load_res = catch_unwind(AssertUnwindSafe(|| match config.format {
            PluginFormat::Vst2 => {
                Vst2Instance::load(&config.path, sample_rate, block_size).map(LiveInstance::Vst2)
            }
            PluginFormat::Vst3 => {
                Vst3Instance::load(&config.path, sample_rate, block_size).map(LiveInstance::Vst3)
            }
        }));

        match load_res {
            Ok(Ok(mut inst)) => {
                // Restore saved binary state chunk + explicit parameter overrides.
                if let Some(ref b64) = config.state_b64 {
                    match &mut inst {
                        LiveInstance::Vst2(v) => {
                            v.restore_state_b64(b64);
                        }
                        LiveInstance::Vst3(v) => {
                            v.restore_state_b64(b64);
                        }
                    }
                }
                for (&param_id, &val) in &config.params {
                    match &mut inst {
                        LiveInstance::Vst2(v) => v.set_parameter(param_id, val),
                        LiveInstance::Vst3(v) => v.set_parameter(param_id, val),
                    }
                }
                let status = if config.enabled {
                    PluginStatus::Active
                } else {
                    PluginStatus::Bypassed
                };
                Self {
                    id,
                    config,
                    status,
                    instance: Some(inst),
                }
            }
            Ok(Err(e)) => Self {
                id,
                config,
                status: PluginStatus::Unavailable(e.to_string()),
                instance: None,
            },
            Err(_) => Self {
                id,
                config,
                status: PluginStatus::Crashed("Plugin panicked during load".into()),
                instance: None,
            },
        }
    }

    pub fn parameters(&self) -> Vec<PluginParamInfo> {
        match &self.instance {
            Some(LiveInstance::Vst2(v)) => v.parameters(),
            Some(LiveInstance::Vst3(v)) => v.parameters(),
            None => Vec::new(),
        }
    }

    pub fn set_parameter(&mut self, param_id: u32, value: f32) {
        self.config.params.insert(param_id, value);
        match &mut self.instance {
            Some(LiveInstance::Vst2(v)) => v.set_parameter(param_id, value),
            Some(LiveInstance::Vst3(v)) => v.set_parameter(param_id, value),
            None => {}
        }
    }

    pub fn capture_state_b64(&mut self) -> Option<String> {
        let b64 = match &self.instance {
            Some(LiveInstance::Vst2(v)) => v.save_state_b64(),
            Some(LiveInstance::Vst3(v)) => v.save_state_b64(),
            None => None,
        };
        if b64.is_some() {
            self.config.state_b64 = b64.clone();
        }
        b64
    }

    pub fn has_editor(&self) -> bool {
        match &self.instance {
            Some(LiveInstance::Vst2(v)) => v.has_editor(),
            Some(LiveInstance::Vst3(v)) => v.has_editor(),
            None => false,
        }
    }

    pub fn open_editor(&mut self) -> Result<(), PluginError> {
        match &mut self.instance {
            Some(LiveInstance::Vst2(v)) => v.open_editor(),
            Some(LiveInstance::Vst3(v)) => v.open_editor(),
            None => Err(PluginError::EditorUnavailable("Plugin is not loaded".into())),
        }
    }

    pub fn poll_editor_idle(&mut self) {
        match &mut self.instance {
            Some(LiveInstance::Vst2(v)) => v.poll_editor_idle(),
            Some(LiveInstance::Vst3(v)) => v.poll_editor_idle(),
            None => {}
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32, block_size: usize) {
        match &mut self.instance {
            Some(LiveInstance::Vst2(v)) => v.set_sample_rate(sample_rate, block_size),
            Some(LiveInstance::Vst3(v)) => v.set_sample_rate(sample_rate, block_size),
            None => {}
        }
    }

    pub fn process_planar(&mut self, channels: &mut [Vec<f64>], num_frames: usize) {
        if !self.config.enabled || matches!(self.status, PluginStatus::Crashed(_)) {
            return;
        }
        let wet = self.config.wet_mix;
        let Some(ref mut inst) = self.instance else {
            return;
        };
        let res = catch_unwind(AssertUnwindSafe(|| match inst {
            LiveInstance::Vst2(v) => v.process_planar(channels, num_frames, wet),
            LiveInstance::Vst3(v) => v.process_planar(channels, num_frames, wet),
        }));
        if res.is_err() {
            self.status = PluginStatus::Crashed("Plugin panicked during audio processing — bypassed".into());
            self.config.enabled = false;
        }
    }
}

/// Thread-safe ordered VST2/VST3 plugin chain shared between the GUI and the IPC audio bridge.
pub struct PluginRack {
    inner: Arc<Mutex<PluginRackInner>>,
}

struct PluginRackInner {
    enabled: bool,
    sample_rate: u32,
    block_size: usize,
    slots: Vec<LoadedPluginSlot>,
}

impl Clone for PluginRack {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl PluginRack {
    pub fn new(sample_rate: u32, block_size: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(PluginRackInner {
                enabled: true,
                sample_rate: sample_rate.max(8_000),
                block_size: block_size.clamp(64, 4096),
                slots: Vec::new(),
            })),
        }
    }

    /// Synchronize loaded plugin instances with `PluginRackConfig`, keeping already-loaded
    /// plugin instances alive in place to preserve native editor windows & internal state.
    pub fn sync_config(&self, cfg: &PluginRackConfig) {
        let mut inner = self.inner.lock();
        inner.enabled = cfg.enabled;
        let sr = inner.sample_rate;
        let blk = inner.block_size;

        let mut existing: std::collections::HashMap<Uuid, LoadedPluginSlot> = inner
            .slots
            .drain(..)
            .map(|s| (s.id, s))
            .collect();

        for slot_cfg in &cfg.slots {
            if let Some(mut slot) = existing.remove(&slot_cfg.id) {
                slot.config.enabled = slot_cfg.enabled;
                slot.config.wet_mix = slot_cfg.wet_mix;
                if slot.instance.is_some() && !matches!(slot.status, PluginStatus::Crashed(_)) {
                    slot.status = if slot_cfg.enabled {
                        PluginStatus::Active
                    } else {
                        PluginStatus::Bypassed
                    };
                }
                inner.slots.push(slot);
            } else {
                inner.slots.push(LoadedPluginSlot::load(slot_cfg.clone(), sr, blk));
            }
        }
    }

    pub fn has_active_plugins(&self) -> bool {
        let inner = self.inner.lock();
        inner.enabled
            && inner
                .slots
                .iter()
                .any(|s| s.config.enabled && s.instance.is_some() && s.status == PluginStatus::Active)
    }

    pub fn slot_status(&self, id: Uuid) -> Option<PluginStatus> {
        self.inner
            .lock()
            .slots
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.status.clone())
    }

    pub fn slot_parameters(&self, id: Uuid) -> Vec<PluginParamInfo> {
        self.inner
            .lock()
            .slots
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.parameters())
            .unwrap_or_default()
    }

    pub fn set_slot_parameter(&self, id: Uuid, param_id: u32, value: f32) {
        if let Some(slot) = self.inner.lock().slots.iter_mut().find(|s| s.id == id) {
            slot.set_parameter(param_id, value);
        }
    }

    pub fn capture_slot_state(&self, id: Uuid) -> Option<String> {
        self.inner
            .lock()
            .slots
            .iter_mut()
            .find(|s| s.id == id)
            .and_then(|s| s.capture_state_b64())
    }

    pub fn open_slot_editor(&self, id: Uuid) -> Result<(), PluginError> {
        let mut inner = self.inner.lock();
        let slot = inner
            .slots
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| PluginError::EditorUnavailable("Slot not found".into()))?;
        slot.open_editor()
    }

    pub fn poll_editors(&self) {
        let mut inner = self.inner.lock();
        for slot in &mut inner.slots {
            slot.poll_editor_idle();
        }
    }

    pub fn process_planar(&self, channels: &mut [Vec<f64>], num_frames: usize, sample_rate: u32) {
        let Some(mut inner) = self.inner.try_lock() else {
            return;
        };
        if !inner.enabled || inner.slots.is_empty() {
            return;
        }
        if inner.sample_rate != sample_rate || inner.block_size < num_frames {
            inner.sample_rate = sample_rate;
            inner.block_size = inner.block_size.max(num_frames);
            let sr = inner.sample_rate;
            let blk = inner.block_size;
            for slot in &mut inner.slots {
                slot.set_sample_rate(sr, blk);
            }
        }
        for slot in &mut inner.slots {
            slot.process_planar(channels, num_frames);
        }
    }
}
