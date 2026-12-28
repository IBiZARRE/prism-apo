use prism_core::DynamicsConfig;

use crate::{db_to_linear, linear_to_db};

const MAX_CH: usize = 8;
const MAX_LOOKAHEAD_SAMPLES: usize = 1024;

/// High-fidelity studio Dynamics stage:
/// 1. Multichannel-linked Soft-Knee RMS/Peak Compressor
/// 2. Optional warm tanh Soft Clipper
/// 3. 4x True-Peak Lookahead Brickwall Limiter (prevents inter-sample clipping into Windows DAC)
pub struct DynamicsProcessor {
    sample_rate: f64,
    config: DynamicsConfig,
    comp_env_db: f64,
    lim_gain: f64,
    last_gain_reduction_db: f64,
    lookahead_buf: [[f64; MAX_LOOKAHEAD_SAMPLES]; MAX_CH],
    lookahead_pos: usize,
    lookahead_len: usize,
    /// Previous 3 samples per channel for 4x cubic Catmull-Rom inter-sample true-peak detection.
    tp_hist: [[f64; 3]; MAX_CH],
}

impl DynamicsProcessor {
    pub fn new(sample_rate: f64) -> Self {
        let mut p = Self {
            sample_rate: sample_rate.max(8_000.0),
            config: DynamicsConfig::default(),
            comp_env_db: -120.0,
            lim_gain: 1.0,
            last_gain_reduction_db: 0.0,
            lookahead_buf: [[0.0; MAX_LOOKAHEAD_SAMPLES]; MAX_CH],
            lookahead_pos: 0,
            lookahead_len: 120,
            tp_hist: [[0.0; 3]; MAX_CH],
        };
        p.update_lookahead();
        p
    }

    pub fn set_sample_rate(&mut self, sample_rate: f64, config: &DynamicsConfig) {
        self.sample_rate = sample_rate.max(8_000.0);
        self.apply_config(config);
    }

    pub fn apply_config(&mut self, config: &DynamicsConfig) {
        self.config = config.clone();
        self.update_lookahead();
    }

    fn update_lookahead(&mut self) {
        let samples = ((self.config.limiter_lookahead_ms.clamp(0.0, 10.0) * 0.001)
            * self.sample_rate)
            .round() as usize;
        self.lookahead_len = samples.clamp(1, MAX_LOOKAHEAD_SAMPLES - 1);
    }

    pub fn reset(&mut self) {
        self.comp_env_db = -120.0;
        self.lim_gain = 1.0;
        self.last_gain_reduction_db = 0.0;
        self.lookahead_buf = [[0.0; MAX_LOOKAHEAD_SAMPLES]; MAX_CH];
        self.lookahead_pos = 0;
        self.tp_hist = [[0.0; 3]; MAX_CH];
    }

    pub fn gain_reduction_db(&self) -> f64 {
        self.last_gain_reduction_db
    }

    #[inline]
    fn estimate_true_peak_4x(y0: f64, y1: f64, y2: f64, y3: f64) -> f64 {
        let mut peak = y1.abs().max(y2.abs());
        // Evaluate Catmull-Rom polynomial at t = 0.25, 0.50, 0.75 between y1 and y2.
        let c0 = y1;
        let c1 = 0.5 * (y2 - y0);
        let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
        for &t in &[0.25_f64, 0.50, 0.75] {
            let v = ((c3 * t + c2) * t + c1) * t + c0;
            peak = peak.max(v.abs());
        }
        peak
    }

    pub fn process_planar(&mut self, channels: &mut [Vec<f64>], num_frames: usize) {
        let ch_count = channels.len().min(MAX_CH);
        if ch_count == 0 || num_frames == 0 {
            return;
        }

        let mut max_gr_db = 0.0_f64;

        // 1. Multichannel-linked Soft-Knee Compressor
        if self.config.compressor_enabled {
            let thresh = self.config.comp_threshold_db;
            let ratio = self.config.comp_ratio.max(1.0);
            let knee = self.config.comp_knee_db.max(0.0);
            let makeup = db_to_linear(self.config.comp_makeup_db);
            let atk_coeff = (-1.0 / (self.config.comp_attack_ms.max(0.1) * 0.001 * self.sample_rate)).exp();
            let rel_coeff = (-1.0 / (self.config.comp_release_ms.max(1.0) * 0.001 * self.sample_rate)).exp();

            for i in 0..num_frames {
                let mut linked_peak = 0.0_f64;
                for ch in 0..ch_count {
                    linked_peak = linked_peak.max(channels[ch][i].abs());
                }
                let in_db = linear_to_db(linked_peak);
                let coeff = if in_db > self.comp_env_db {
                    atk_coeff
                } else {
                    rel_coeff
                };
                self.comp_env_db = coeff * self.comp_env_db + (1.0 - coeff) * in_db;

                let over_db = self.comp_env_db - thresh;
                let gr_db = if knee > 0.01 && over_db > -knee * 0.5 && over_db < knee * 0.5 {
                    let x = over_db + knee * 0.5;
                    -((1.0 - 1.0 / ratio) * x * x) / (2.0 * knee)
                } else if over_db > 0.0 {
                    -(over_db * (1.0 - 1.0 / ratio))
                } else {
                    0.0
                };

                max_gr_db = max_gr_db.min(gr_db);
                let gain = db_to_linear(gr_db) * makeup;
                for ch in 0..ch_count {
                    channels[ch][i] *= gain;
                }
            }
        }

        // 2. Optional Analog-Style Tanh Soft Clipper
        if self.config.soft_clip_enabled {
            let drive = db_to_linear(self.config.soft_clip_drive_db.clamp(0.0, 24.0));
            let inv_tanh = 1.0 / drive.tanh().max(1e-6);
            for ch in 0..ch_count {
                for s in channels[ch][..num_frames].iter_mut() {
                    *s = (*s * drive).tanh() * inv_tanh;
                }
            }
        }

        // 3. True-Peak Lookahead Brickwall Limiter
        if self.config.limiter_enabled {
            let ceiling = db_to_linear(self.config.limiter_ceiling_db.clamp(-12.0, 0.0));
            let rel_coeff = (-1.0
                / (self.config.limiter_release_ms.max(5.0) * 0.001 * self.sample_rate))
                .exp();
            let atk_coeff = (-1.0 / (self.lookahead_len as f64).max(1.0)).exp();
            let tp4x = self.config.limiter_true_peak_4x;
            let la_len = self.lookahead_len;

            for i in 0..num_frames {
                let mut frame_peak = 0.0_f64;
                for ch in 0..ch_count {
                    let x = channels[ch][i];
                    let p = if tp4x {
                        let [y0, y1, y2] = self.tp_hist[ch];
                        let tp = Self::estimate_true_peak_4x(y0, y1, y2, x);
                        self.tp_hist[ch] = [y1, y2, x];
                        tp.max(x.abs())
                    } else {
                        x.abs()
                    };
                    frame_peak = frame_peak.max(p);
                }

                let target_gain = if frame_peak > ceiling {
                    ceiling / frame_peak
                } else {
                    1.0
                };

                if target_gain < self.lim_gain {
                    // Fast attack bounded by lookahead window + immediate brickwall guard.
                    self.lim_gain = (atk_coeff * self.lim_gain + (1.0 - atk_coeff) * target_gain)
                        .min(target_gain);
                } else {
                    self.lim_gain = rel_coeff * self.lim_gain + (1.0 - rel_coeff) * target_gain;
                }

                let read_pos = (self.lookahead_pos + MAX_LOOKAHEAD_SAMPLES - la_len)
                    % MAX_LOOKAHEAD_SAMPLES;
                for ch in 0..ch_count {
                    let delayed = self.lookahead_buf[ch][read_pos];
                    self.lookahead_buf[ch][self.lookahead_pos] = channels[ch][i];
                    let mut out = delayed * self.lim_gain;
                    // Strict brickwall clamp guarantees zero overshoot even on instantaneous step edges.
                    if out > ceiling {
                        out = ceiling;
                    } else if out < -ceiling {
                        out = -ceiling;
                    }
                    channels[ch][i] = out;
                }
                self.lookahead_pos = (self.lookahead_pos + 1) % MAX_LOOKAHEAD_SAMPLES;

                let lim_gr_db = linear_to_db(self.lim_gain);
                max_gr_db = max_gr_db.min(lim_gr_db);
            }
        }

        self.last_gain_reduction_db = max_gr_db;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brickwall_limiter_never_exceeds_ceiling() {
        let mut dyn_proc = DynamicsProcessor::new(48_000.0);
        let cfg = DynamicsConfig {
            compressor_enabled: false,
            limiter_enabled: true,
            limiter_ceiling_db: -1.0,
            limiter_lookahead_ms: 2.0,
            limiter_true_peak_4x: true,
            ..DynamicsConfig::default()
        };
        dyn_proc.apply_config(&cfg);

        let hot_sine: Vec<f64> = (0..1024)
            .map(|i| 3.5 * (2.0 * std::f64::consts::PI * 1000.0 * (i as f64) / 48_000.0).sin())
            .collect();
        let mut chs = vec![hot_sine.clone(), hot_sine];
        dyn_proc.process_planar(&mut chs, 1024);

        let ceiling = db_to_linear(-1.0) + 1e-9;
        for &s in &chs[0] {
            assert!(s.abs() <= ceiling, "sample {s} exceeded ceiling {ceiling}");
        }
        assert!(dyn_proc.gain_reduction_db() < -5.0);
    }
}
