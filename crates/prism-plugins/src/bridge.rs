use prism_core::ipc::{
    AudioBridgeBlock, ShmHandle, AUDIO_BRIDGE_SHM_NAME, BRIDGE_IDLE, BRIDGE_REQUEST_READY,
    BRIDGE_RESPONSE_READY, MAX_BRIDGE_CHANNELS, MAX_BRIDGE_FRAMES, PRISM_SHM_MAGIC,
    PRISM_SHM_VERSION,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::host::PluginRack;

/// APO-side client running inside `audiodg.exe` (`prism_apo.dll`).
/// Sends planar audio to the user-session `AudioBridgeServer` over lock-free shared memory
/// with a strict ~2.5 ms timeout so a stalled or crashed VST plugin NEVER disrupts Windows audio.
pub struct AudioBridgeClient {
    shm: Option<ShmHandle<AudioBridgeBlock>>,
}

impl AudioBridgeClient {
    pub fn connect() -> Self {
        let shm = ShmHandle::<AudioBridgeBlock>::open_or_create(AUDIO_BRIDGE_SHM_NAME).ok();
        Self { shm }
    }

    pub fn is_host_alive(&self) -> bool {
        self.shm
            .as_ref()
            .is_some_and(|s| s.as_ref().header.host_alive.load(Ordering::Acquire) != 0)
    }

    /// Process planar f64 audio through the user-session VST2/VST3 host.
    /// Returns `true` if processed, or `false` if bypassed (host offline / timeout).
    pub fn process_planar(
        &mut self,
        channels: &mut [Vec<f64>],
        num_frames: usize,
        sample_rate: u32,
    ) -> bool {
        let Some(ref mut shm) = self.shm else {
            return false;
        };
        let block = shm.as_mut();
        if block.header.host_alive.load(Ordering::Acquire) == 0 {
            return false;
        }
        let ch = channels.len().min(MAX_BRIDGE_CHANNELS);
        if ch == 0 || num_frames == 0 || num_frames > MAX_BRIDGE_FRAMES {
            return false;
        }
        if block.header.state.load(Ordering::Acquire) != BRIDGE_IDLE {
            // Host still finishing a prior block; bypass this block cleanly rather than blocking.
            block.header.timeout_count.fetch_add(1, Ordering::Relaxed);
            return false;
        }

        // Pack planar f64 -> interleaved f32 in shared memory.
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

        // Tight spin-wait bounded to 2.5 ms (well inside a 10 ms WASAPI quantum).
        let deadline = Instant::now() + Duration::from_micros(2500);
        let mut spins = 0u32;
        while block.header.state.load(Ordering::Acquire) != BRIDGE_RESPONSE_READY {
            if spins < 200 {
                std::hint::spin_loop();
                spins += 1;
            } else if Instant::now() >= deadline {
                block.header.timeout_count.fetch_add(1, Ordering::Relaxed);
                block.header.state.store(BRIDGE_IDLE, Ordering::Release);
                return false;
            } else {
                thread::yield_now();
            }
        }

        // Unpack interleaved f32 -> planar f64.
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
        true
    }
}

/// User-session server thread running inside `prism-apo.exe`.
/// Processes audio blocks sent by `prism_apo.dll` through the user's VST2 (ReaPlugs) / VST3 rack.
pub struct AudioBridgeServer {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl AudioBridgeServer {
    pub fn start(rack: PluginRack) -> std::io::Result<Self> {
        let mut shm = ShmHandle::<AudioBridgeBlock>::open_or_create(AUDIO_BRIDGE_SHM_NAME)?;
        {
            let b = shm.as_mut();
            b.header.magic = PRISM_SHM_MAGIC;
            b.header.version = PRISM_SHM_VERSION;
            b.header.state.store(BRIDGE_IDLE, Ordering::Release);
            b.header.host_alive.store(1, Ordering::Release);
        }

        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let handle = thread::Builder::new()
            .name("prism-plugin-bridge".into())
            .spawn(move || {
                let mut planar = vec![vec![0.0_f64; MAX_BRIDGE_FRAMES]; MAX_BRIDGE_CHANNELS];
                let mut idle_spins: u32 = 0;

                while !stop_flag.load(Ordering::Relaxed) {
                    let block = shm.as_mut();
                    let active = rack.has_active_plugins();
                    block
                        .header
                        .host_alive
                        .store(u32::from(active), Ordering::Release);

                    if block.header.state.load(Ordering::Acquire) == BRIDGE_REQUEST_READY {
                        idle_spins = 0;
                        let sr = block.header.sample_rate.load(Ordering::Relaxed).max(8_000);
                        let ch = (block.header.channels.load(Ordering::Relaxed) as usize)
                            .clamp(1, MAX_BRIDGE_CHANNELS);
                        let frames = (block.header.frames.load(Ordering::Relaxed) as usize)
                            .min(MAX_BRIDGE_FRAMES);

                        for f in 0..frames {
                            let base = f * ch;
                            for c in 0..ch {
                                planar[c][f] = f64::from(block.input[base + c]);
                            }
                        }

                        rack.process_planar(&mut planar[..ch], frames, sr);

                        for f in 0..frames {
                            let base = f * ch;
                            for c in 0..ch {
                                block.output[base + c] = planar[c][f] as f32;
                            }
                        }
                        block
                            .header
                            .state
                            .store(BRIDGE_RESPONSE_READY, Ordering::Release);
                    } else if idle_spins < 250 {
                        std::hint::spin_loop();
                        idle_spins += 1;
                    } else {
                        thread::sleep(Duration::from_micros(400));
                    }
                }

                shm.as_ref().header.host_alive.store(0, Ordering::Release);
            })?;

        Ok(Self {
            stop,
            handle: Some(handle),
        })
    }
}

impl Drop for AudioBridgeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
