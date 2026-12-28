use prism_core::{ChannelTarget, EqConfig};

use crate::biquad::Biquad;
use crate::db_to_linear;

const MAX_CH: usize = 8;

struct BandState {
    enabled: bool,
    target: ChannelTarget,
    filters: [Biquad; MAX_CH],
}

/// Multi-channel 64-bit Parametric Equalizer with automatic headroom protection.
pub struct ParametricEq {
    sample_rate: f64,
    enabled: bool,
    effective_preamp_linear: f64,
    effective_preamp_db: f64,
    bands: Vec<BandState>,
}

impl ParametricEq {
    pub fn new(sample_rate: f64) -> Self {
        Self {
            sample_rate: sample_rate.max(8_000.0),
            enabled: true,
            effective_preamp_linear: 1.0,
            effective_preamp_db: 0.0,
            bands: Vec::new(),
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: f64, config: &EqConfig) {
        self.sample_rate = sample_rate.max(8_000.0);
        self.apply_config(config);
    }

    pub fn apply_config(&mut self, config: &EqConfig) {
        self.enabled = config.enabled;

        // Resize band list while preserving filter delay states when band count matches.
        if self.bands.len() != config.bands.len() {
            self.bands = config
                .bands
                .iter()
                .map(|b| {
                    let bq = Biquad::design(
                        b.filter_type,
                        self.sample_rate,
                        b.freq_hz,
                        b.gain_db,
                        b.q,
                    );
                    BandState {
                        enabled: b.enabled,
                        target: b.channel_target,
                        filters: [bq; MAX_CH],
                    }
                })
                .collect();
        } else {
            for (state, cfg) in self.bands.iter_mut().zip(config.bands.iter()) {
                state.enabled = cfg.enabled;
                state.target = cfg.channel_target;
                for f in &mut state.filters {
                    f.update_coefficients(
                        cfg.filter_type,
                        self.sample_rate,
                        cfg.freq_hz,
                        cfg.gain_db,
                        cfg.q,
                    );
                }
            }
        }

        let auto_cut = if config.auto_headroom {
            compute_auto_headroom_db(config, self.sample_rate)
        } else {
            0.0
        };
        self.effective_preamp_db = config.preamp_db + auto_cut;
        self.effective_preamp_linear = db_to_linear(self.effective_preamp_db);
    }

    pub fn effective_preamp_db(&self) -> f64 {
        self.effective_preamp_db
    }

    pub fn reset(&mut self) {
        for band in &mut self.bands {
            for f in &mut band.filters {
                f.reset();
            }
        }
    }

    /// Process planar audio channels in-place (allocation-free).
    pub fn process_planar(&mut self, channels: &mut [Vec<f64>], num_frames: usize) {
        if !self.enabled {
            return;
        }
        let ch_count = channels.len().min(MAX_CH);
        let preamp = self.effective_preamp_linear;

        for ch in 0..ch_count {
            let buf = &mut channels[ch][..num_frames];
            if (preamp - 1.0).abs() > 1e-9 {
                for s in buf.iter_mut() {
                    *s *= preamp;
                }
            }
            for band in &mut self.bands {
                if !band.enabled || !band.target.matches(ch) {
                    continue;
                }
                let filter = &mut band.filters[ch];
                for s in buf.iter_mut() {
                    *s = filter.process_sample(*s);
                }
            }
        }
    }
}

/// Evaluate total analytical EQ curve (in dB) at `freq_hz` for UI plotting & headroom estimation.
pub fn evaluate_eq_response_db(config: &EqConfig, freq_hz: f64, sample_rate: f64) -> f64 {
    if !config.enabled {
        return 0.0;
    }
    let mut total_db = 0.0;
    for band in &config.bands {
        if !band.enabled {
            continue;
        }
        let bq = Biquad::design(
            band.filter_type,
            sample_rate,
            band.freq_hz,
            band.gain_db,
            band.q,
        );
        total_db += bq.magnitude_db(freq_hz, sample_rate);
    }
    total_db
}

/// Calculate negative dB headroom offset to prevent positive EQ boosts from clipping.
pub fn compute_auto_headroom_db(config: &EqConfig, sample_rate: f64) -> f64 {
    if !config.enabled {
        return 0.0;
    }
    let mut max_boost_db = 0.0_f64;
    let steps = 160;
    let f_min = 20.0_f64.ln();
    let f_max = (sample_rate * 0.48).min(20_000.0).max(100.0).ln();
    for i in 0..=steps {
        let frac = (i as f64) / (steps as f64);
        let freq = (f_min + frac * (f_max - f_min)).exp();
        let db = evaluate_eq_response_db(config, freq, sample_rate);
        if db > max_boost_db {
            max_boost_db = db;
        }
    }
    if max_boost_db > 0.05 {
        -max_boost_db
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_core::{EqBand, FilterType};

    #[test]
    fn auto_headroom_offsets_positive_boost() {
        let cfg = EqConfig {
            enabled: true,
            preamp_db: 0.0,
            auto_headroom: true,
            bands: vec![EqBand::new(FilterType::Peaking, 1000.0, 6.0, 1.0)],
        };
        let cut = compute_auto_headroom_db(&cfg, 48_000.0);
        assert!((cut - (-6.0)).abs() < 0.15, "expected ~-6 dB, got {cut}");
    }
}
