//! Built-in real-time DSP audition & test signal generator so users can inspect
//! EQ curves, FFT convolver impact, 7.1 surround virtualization, VST plugins,
//! and limiter gain reduction live inside PrismAPO even without active audio playback.

use std::f64::consts::TAU;

use prism_core::ipc::TelemetrySnapshot;
use prism_core::RackConfig;
use prism_dsp::PrismDspEngine;
use prism_plugins::PluginRack;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditionSignal {
    Off,
    PinkNoise,
    SineSweep,
    Surround71Walk,
}

impl AuditionSignal {
    pub const ALL: [AuditionSignal; 4] = [
        Self::Off,
        Self::PinkNoise,
        Self::SineSweep,
        Self::Surround71Walk,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off (Live Windows Audio)",
            Self::PinkNoise => "Test: Studio Pink Noise (-14 dBFS)",
            Self::SineSweep => "Test: Log Sine Sweep (20 Hz - 20 kHz)",
            Self::Surround71Walk => "Test: 7.1 Channel Walk",
        }
    }
}

pub struct AuditionEngine {
    pub signal: AuditionSignal,
    engine: PrismDspEngine,
    channels: usize,
    sample_rate: u32,
    rng_state: u64,
    pink_b: [f64; 7],
    phase: f64,
    sweep_pos: f64,
    walk_sample: u64,
    buf_in: Vec<f32>,
    buf_out: Vec<f32>,
}

impl AuditionEngine {
    pub fn new(config: &RackConfig) -> Self {
        let sr = 48_000;
        let ch = 2;
        Self {
            signal: AuditionSignal::Off,
            engine: PrismDspEngine::new(sr, ch, config.clone()),
            channels: ch,
            sample_rate: sr,
            rng_state: 0x9E37_79B9_7F4A_7C15,
            pink_b: [0.0; 7],
            phase: 0.0,
            sweep_pos: 0.0,
            walk_sample: 0,
            buf_in: vec![0.0; 512 * 8],
            buf_out: vec![0.0; 512 * 8],
        }
    }

    pub fn apply_config(&mut self, config: &RackConfig) {
        self.engine.apply_config(config);
    }

    /// Generate and process one 512-frame block through `PrismDspEngine` + `PluginRack`,
    /// returning a live `TelemetrySnapshot` for RTA + meters.
    pub fn step(&mut self, plugin_rack: &PluginRack) -> Option<TelemetrySnapshot> {
        if self.signal == AuditionSignal::Off {
            return None;
        }

        let target_ch = match self.signal {
            AuditionSignal::Surround71Walk => 8,
            _ => 2,
        };
        if self.channels != target_ch {
            self.channels = target_ch;
            self.engine.reconfigure_stream(self.sample_rate, target_ch);
        }

        let frames = 512usize;
        let ch = self.channels;
        let total = frames * ch;
        self.buf_in[..total].fill(0.0);

        match self.signal {
            AuditionSignal::Off => return None,
            AuditionSignal::PinkNoise => {
                for f in 0..frames {
                    let p = self.next_pink() * 0.22;
                    let base = f * ch;
                    self.buf_in[base] = p as f32;
                    if ch > 1 {
                        let p2 = self.next_pink() * 0.22;
                        self.buf_in[base + 1] = p2 as f32;
                    }
                }
            }
            AuditionSignal::SineSweep => {
                let sr = f64::from(self.sample_rate);
                let f_min = 20.0_f64;
                let f_max = 20_000.0_f64;
                let ratio = f_max / f_min;
                for f in 0..frames {
                    let freq = f_min * ratio.powf(self.sweep_pos);
                    self.phase = (self.phase + TAU * freq / sr) % TAU;
                    self.sweep_pos = (self.sweep_pos + 1.0 / (sr * 6.0)) % 1.0;
                    let s = (self.phase.sin() * 0.28) as f32;
                    let base = f * ch;
                    for c in 0..ch {
                        self.buf_in[base + c] = s;
                    }
                }
            }
            AuditionSignal::Surround71Walk => {
                let sr = f64::from(self.sample_rate);
                let freqs = [440.0, 523.25, 659.25, 70.0, 392.0, 493.88, 587.33, 783.99];
                for f in 0..frames {
                    let active_ch = ((self.walk_sample / 36_000) % 8) as usize;
                    let freq = freqs[active_ch];
                    self.phase = (self.phase + TAU * freq / sr) % TAU;
                    let s = (self.phase.sin() * 0.35) as f32;
                    self.buf_in[f * ch + active_ch] = s;
                    self.walk_sample = self.walk_sample.wrapping_add(1);
                }
            }
        }

        let mut hook = |planar: &mut [Vec<f64>], n: usize, rate: u32| {
            plugin_rack.process_planar(planar, n, rate);
        };
        self.engine.process_interleaved(
            &self.buf_in[..total],
            &mut self.buf_out[..total],
            frames,
            Some(&mut hook),
        );

        let t = self.engine.telemetry();
        Some(TelemetrySnapshot {
            apo_heartbeat: 0,
            sample_rate: t.sample_rate,
            channels: t.channels as u32,
            cpu_load_pct: 0.4,
            input_peak_db: t.input_peak_db,
            output_peak_db: t.output_peak_db,
            gain_reduction_db: t.gain_reduction_db,
            spectrum_db: t.spectrum_db,
            plugin_bridge_ready: plugin_rack.has_active_plugins(),
        })
    }

    fn next_white(&mut self) -> f64 {
        // xorshift64*
        let mut x = self.rng_state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng_state = x;
        let bits = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        ((bits >> 11) as f64 / ((1u64 << 53) as f64)) * 2.0 - 1.0
    }

    fn next_pink(&mut self) -> f64 {
        let w = self.next_white();
        self.pink_b[0] = 0.99886 * self.pink_b[0] + w * 0.0555179;
        self.pink_b[1] = 0.99332 * self.pink_b[1] + w * 0.0750759;
        self.pink_b[2] = 0.96900 * self.pink_b[2] + w * 0.1538520;
        self.pink_b[3] = 0.86650 * self.pink_b[3] + w * 0.3104856;
        self.pink_b[4] = 0.55000 * self.pink_b[4] + w * 0.5329522;
        self.pink_b[5] = -0.7616 * self.pink_b[5] - w * 0.0168980;
        let pink = self.pink_b[0]
            + self.pink_b[1]
            + self.pink_b[2]
            + self.pink_b[3]
            + self.pink_b[4]
            + self.pink_b[5]
            + self.pink_b[6]
            + w * 0.5362;
        self.pink_b[6] = w * 0.115926;
        pink * 0.14
    }
}
