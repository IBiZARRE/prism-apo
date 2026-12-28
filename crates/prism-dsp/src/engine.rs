use prism_core::{RackConfig, StageKind, SPECTRUM_BINS};

use crate::analyzer::SpectrumAnalyzer;
use crate::convolver::PartitionedConvolver;
use crate::dynamics::DynamicsProcessor;
use crate::eq::ParametricEq;
use crate::surround::SurroundProcessor;
use crate::{db_to_linear, linear_to_db};

const MAX_CH: usize = 8;

/// Live metering snapshot produced by `PrismDspEngine`.
#[derive(Debug, Clone)]
pub struct DspTelemetry {
    pub sample_rate: u32,
    pub channels: usize,
    pub input_peak_db: [f32; MAX_CH],
    pub output_peak_db: [f32; MAX_CH],
    pub gain_reduction_db: f32,
    pub spectrum_db: [f32; SPECTRUM_BINS],
}

impl Default for DspTelemetry {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
            input_peak_db: [-96.0; MAX_CH],
            output_peak_db: [-96.0; MAX_CH],
            gain_reduction_db: 0.0,
            spectrum_db: [-96.0; SPECTRUM_BINS],
        }
    }
}

/// Optional callback hook executed when `StageKind::PluginRack` runs in the signal chain.
/// Used by `prism_apo.dll` (via shared-memory audio bridge) and `prism-app` (live audition).
pub type PluginStageHook<'a> = dyn FnMut(&mut [Vec<f64>], usize, u32) + 'a;

/// Master 64-bit floating-point real-time DSP engine shared identically by
/// `prism_apo.dll` (Windows Audio Engine) and `prism-app` (live preview & audition).
pub struct PrismDspEngine {
    sample_rate: u32,
    channels: usize,
    config: RackConfig,
    eq: ParametricEq,
    convolver: PartitionedConvolver,
    surround: SurroundProcessor,
    dynamics: DynamicsProcessor,
    analyzer: SpectrumAnalyzer,
    /// Pre-allocated planar scratch buffers (zero heap allocations during `process_interleaved`).
    planar: Vec<Vec<f64>>,
    telemetry: DspTelemetry,
}

impl PrismDspEngine {
    pub fn new(sample_rate: u32, channels: usize, config: RackConfig) -> Self {
        let sr = sample_rate.max(8_000);
        let ch = channels.clamp(1, MAX_CH);
        let mut engine = Self {
            sample_rate: sr,
            channels: ch,
            config: config.clone(),
            eq: ParametricEq::new(f64::from(sr)),
            convolver: PartitionedConvolver::new(sr),
            surround: SurroundProcessor::new(f64::from(sr)),
            dynamics: DynamicsProcessor::new(f64::from(sr)),
            analyzer: SpectrumAnalyzer::new(f64::from(sr)),
            planar: vec![vec![0.0; 4096]; ch],
            telemetry: DspTelemetry {
                sample_rate: sr,
                channels: ch,
                ..DspTelemetry::default()
            },
        };
        engine.apply_config(&config);
        engine
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn telemetry(&self) -> &DspTelemetry {
        &self.telemetry
    }

    pub fn effective_eq_preamp_db(&self) -> f64 {
        self.eq.effective_preamp_db()
    }

    pub fn reconfigure_stream(&mut self, sample_rate: u32, channels: usize) {
        let sr = sample_rate.max(8_000);
        let ch = channels.clamp(1, MAX_CH);
        let sr_changed = self.sample_rate != sr;
        let ch_changed = self.channels != ch;
        self.sample_rate = sr;
        self.channels = ch;
        self.telemetry.sample_rate = sr;
        self.telemetry.channels = ch;

        if ch_changed {
            self.planar = vec![vec![0.0; 4096]; ch];
        }
        if sr_changed {
            self.eq.set_sample_rate(f64::from(sr), &self.config.eq);
            self.convolver.apply_config(&self.config.convolver, sr);
            self.surround
                .set_sample_rate(f64::from(sr), &self.config.surround);
            self.dynamics
                .set_sample_rate(f64::from(sr), &self.config.dynamics);
            self.analyzer.set_sample_rate(f64::from(sr));
        }
    }

    pub fn apply_config(&mut self, config: &RackConfig) {
        self.config = config.clone();
        self.eq.apply_config(&config.eq);
        self.convolver
            .apply_config(&config.convolver, self.sample_rate);
        self.surround.apply_config(&config.surround);
        self.dynamics.apply_config(&config.dynamics);
    }

    pub fn reset(&mut self) {
        self.eq.reset();
        self.convolver.reset();
        self.surround.reset();
        self.dynamics.reset();
        self.analyzer.reset();
    }

    /// Algorithmic DSP latency in samples (true-peak limiter 1.5 ms lookahead when enabled).
    pub fn latency_samples(&self) -> usize {
        if !self.config.master_bypass && self.config.dynamics.limiter_enabled {
            ((f64::from(self.sample_rate) * 0.0015).round() as usize).clamp(16, 512)
        } else {
            0
        }
    }

    /// Process interleaved `f32` audio in-place with zero pointer aliasing.
    pub fn process_interleaved_in_place(
        &mut self,
        buffer: &mut [f32],
        num_frames: usize,
        plugin_hook: Option<&mut PluginStageHook<'_>>,
    ) {
        let ch = self.channels;
        let total_samples = num_frames.saturating_mul(ch);
        if total_samples == 0 || buffer.len() < total_samples {
            return;
        }
        self.ensure_planar_capacity(ch, num_frames);

        let mut in_peaks = [0.0_f64; MAX_CH];
        for frame in 0..num_frames {
            let base = frame * ch;
            for c in 0..ch {
                let s = f64::from(buffer[base + c]);
                let s = if s.is_finite() { s } else { 0.0 };
                self.planar[c][frame] = s;
                let a = s.abs();
                if a > in_peaks[c] {
                    in_peaks[c] = a;
                }
            }
        }

        self.process_loaded_planar(buffer, num_frames, ch, in_peaks, plugin_hook);
    }

    /// Process interleaved `f32` audio from Windows WASAPI (`input` -> `output`).
    /// Never panics on odd buffer sizes and performs zero heap allocations in steady state.
    pub fn process_interleaved(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        num_frames: usize,
        plugin_hook: Option<&mut PluginStageHook<'_>>,
    ) {
        let ch = self.channels;
        let total_samples = num_frames.saturating_mul(ch);
        if total_samples == 0 || input.len() < total_samples || output.len() < total_samples {
            return;
        }
        self.ensure_planar_capacity(ch, num_frames);

        // De-interleave f32 -> f64 and measure input peaks.
        let mut in_peaks = [0.0_f64; MAX_CH];
        for frame in 0..num_frames {
            let base = frame * ch;
            for c in 0..ch {
                let s = f64::from(input[base + c]);
                let s = if s.is_finite() { s } else { 0.0 };
                self.planar[c][frame] = s;
                let a = s.abs();
                if a > in_peaks[c] {
                    in_peaks[c] = a;
                }
            }
        }

        self.process_loaded_planar(output, num_frames, ch, in_peaks, plugin_hook);
    }

    fn ensure_planar_capacity(&mut self, ch: usize, num_frames: usize) {
        if self.planar.len() != ch {
            self.planar = vec![vec![0.0; num_frames.max(4096)]; ch];
        }
        for buf in &mut self.planar {
            if buf.len() < num_frames {
                buf.resize(num_frames, 0.0);
            }
        }
    }

    fn process_loaded_planar(
        &mut self,
        output: &mut [f32],
        num_frames: usize,
        ch: usize,
        in_peaks: [f64; MAX_CH],
        mut plugin_hook: Option<&mut PluginStageHook<'_>>,
    ) {
        if !self.config.master_bypass {
            // Apply master gain trim.
            let master_lin = db_to_linear(self.config.master_gain_db);
            if (master_lin - 1.0).abs() > 1e-9 {
                for c in 0..ch {
                    for s in self.planar[c][..num_frames].iter_mut() {
                        *s *= master_lin;
                    }
                }
            }

            // Copy stage order onto the stack (zero heap allocation on the RT thread).
            let mut order_stack = [StageKind::ParametricEq; 8];
            let order_len = self.config.stage_order.len().min(order_stack.len());
            order_stack[..order_len].copy_from_slice(&self.config.stage_order[..order_len]);

            for &stage in &order_stack[..order_len] {
                match stage {
                    StageKind::ParametricEq => {
                        self.eq.process_planar(&mut self.planar, num_frames);
                    }
                    StageKind::Convolver => {
                        self.convolver.process_planar(&mut self.planar, num_frames);
                    }
                    StageKind::Surround => {
                        self.surround.process_planar(&mut self.planar, num_frames);
                    }
                    StageKind::PluginRack => {
                        if self.config.plugins.enabled {
                            if let Some(ref mut hook) = plugin_hook {
                                hook(&mut self.planar, num_frames, self.sample_rate);
                            }
                        }
                    }
                    StageKind::Dynamics => {
                        self.dynamics.process_planar(&mut self.planar, num_frames);
                    }
                }
            }
        }

        // Update live RTA spectrum & measure output peaks, then interleave f64 -> f32.
        self.analyzer.push_planar(&self.planar, num_frames);

        let mut out_peaks = [0.0_f64; MAX_CH];
        for frame in 0..num_frames {
            let base = frame * ch;
            for c in 0..ch {
                let s = self.planar[c][frame];
                let safe = if s.is_finite() {
                    s.clamp(-4.0, 4.0)
                } else {
                    0.0
                };
                let a = safe.abs();
                if a > out_peaks[c] {
                    out_peaks[c] = a;
                }
                output[base + c] = safe as f32;
            }
        }

        // Smooth meter ballistics into telemetry.
        for c in 0..MAX_CH {
            let in_db = (linear_to_db(in_peaks[c]) as f32).clamp(-96.0, 12.0);
            let out_db = (linear_to_db(out_peaks[c]) as f32).clamp(-96.0, 12.0);
            self.telemetry.input_peak_db[c] = smooth_meter(self.telemetry.input_peak_db[c], in_db);
            self.telemetry.output_peak_db[c] =
                smooth_meter(self.telemetry.output_peak_db[c], out_db);
        }
        self.telemetry.gain_reduction_db = if self.config.master_bypass {
            0.0
        } else {
            self.dynamics.gain_reduction_db() as f32
        };
        self.telemetry
            .spectrum_db
            .copy_from_slice(self.analyzer.bins_db());
    }
}

#[inline]
fn smooth_meter(prev_db: f32, target_db: f32) -> f32 {
    if target_db > prev_db {
        target_db
    } else {
        (prev_db - 1.5).max(target_db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_core::{EqBand, FilterType};

    #[test]
    fn full_dsp_chain_processes_71_surround_without_clipping_or_nans() {
        let mut cfg = RackConfig::default();
        cfg.eq.bands = vec![EqBand::new(FilterType::LowShelf, 90.0, 8.0, 0.707)];
        cfg.eq.auto_headroom = false;
        cfg.surround.enabled = true;
        cfg.surround.mode = prism_core::SurroundMode::BinauralHrtf;
        cfg.dynamics.limiter_enabled = true;
        cfg.dynamics.limiter_ceiling_db = -0.5;

        let mut engine = PrismDspEngine::new(48_000, 8, cfg);
        let frames = 512;
        let mut input = vec![0.0_f32; frames * 8];
        for i in 0..frames {
            let s = (2.0 * std::f32::consts::PI * 80.0 * (i as f32) / 48_000.0).sin() * 0.9;
            input[i * 8] = s; // FL
            input[i * 8 + 1] = s; // FR
            input[i * 8 + 6] = s * 0.5; // SL
        }
        let mut output = vec![0.0_f32; frames * 8];
        engine.process_interleaved(&input, &mut output, frames, None);

        let max_allowed = db_to_linear(-0.5) as f32 + 1e-4;
        for &v in &output {
            assert!(v.is_finite());
            assert!(v.abs() <= max_allowed, "clipped sample {v} > {max_allowed}");
        }
        // Check telemetry recorded real energy on Left/Right ears.
        assert!(engine.telemetry().output_peak_db[0] > -40.0);
        assert!(engine.telemetry().output_peak_db[1] > -40.0);
    }
}
