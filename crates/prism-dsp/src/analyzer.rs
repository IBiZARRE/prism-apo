use prism_core::SPECTRUM_BINS;
use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::f64::consts::PI;
use std::sync::Arc;

use crate::linear_to_db;

const FFT_SIZE: usize = 2048;

/// Real-time 2048-point Hann-windowed FFT spectrum analyzer mapped to 64 log-spaced
/// frequency bands (20 Hz .. 20 kHz) with smooth meter ballistics.
pub struct SpectrumAnalyzer {
    sample_rate: f64,
    ring: [f64; FFT_SIZE],
    write_pos: usize,
    samples_since_fft: usize,
    window: [f64; FFT_SIZE],
    fft_buf: Vec<Complex<f64>>,
    fft: Arc<dyn Fft<f64>>,
    bins_db: [f32; SPECTRUM_BINS],
}

impl SpectrumAnalyzer {
    pub fn new(sample_rate: f64) -> Self {
        let mut planner = FftPlanner::<f64>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let mut window = [0.0_f64; FFT_SIZE];
        for (i, w) in window.iter_mut().enumerate() {
            *w = 0.5 * (1.0 - (2.0 * PI * (i as f64) / (FFT_SIZE as f64 - 1.0)).cos());
        }
        Self {
            sample_rate: sample_rate.max(8_000.0),
            ring: [0.0; FFT_SIZE],
            write_pos: 0,
            samples_since_fft: 0,
            window,
            fft_buf: vec![Complex::new(0.0, 0.0); FFT_SIZE],
            fft,
            bins_db: [-96.0; SPECTRUM_BINS],
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: f64) {
        self.sample_rate = sample_rate.max(8_000.0);
    }

    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.write_pos = 0;
        self.samples_since_fft = 0;
        self.bins_db.fill(-96.0);
    }

    pub fn bins_db(&self) -> &[f32; SPECTRUM_BINS] {
        &self.bins_db
    }

    /// Feed planar audio frames into the analyzer (sums to mono for broadband RTA).
    pub fn push_planar(&mut self, channels: &[Vec<f64>], num_frames: usize) {
        if channels.is_empty() || num_frames == 0 {
            return;
        }
        let inv_ch = 1.0 / (channels.len() as f64);
        for i in 0..num_frames {
            let mut sum = 0.0;
            for ch in channels {
                sum += ch[i];
            }
            self.ring[self.write_pos] = sum * inv_ch;
            self.write_pos = (self.write_pos + 1) % FFT_SIZE;
            self.samples_since_fft += 1;
        }

        // Recompute FFT roughly every 512 samples (~10 ms at 48 kHz -> ~90 Hz visual updates).
        if self.samples_since_fft >= 512 {
            self.samples_since_fft = 0;
            self.compute_spectrum();
        }
    }

    fn compute_spectrum(&mut self) {
        for i in 0..FFT_SIZE {
            let idx = (self.write_pos + i) % FFT_SIZE;
            self.fft_buf[i] = Complex::new(self.ring[idx] * self.window[i], 0.0);
        }
        self.fft.process(&mut self.fft_buf);

        let f_min = 20.0_f64.ln();
        let f_max = (self.sample_rate * 0.48).min(20_000.0).max(200.0).ln();
        let bin_hz = self.sample_rate / (FFT_SIZE as f64);
        // Hann window coherent gain compensation = 2 / (0.5 * N) = 4 / N
        let norm = 4.0 / (FFT_SIZE as f64);

        for b in 0..SPECTRUM_BINS {
            let t0 = (b as f64) / (SPECTRUM_BINS as f64);
            let t1 = ((b + 1) as f64) / (SPECTRUM_BINS as f64);
            let hz0 = (f_min + t0 * (f_max - f_min)).exp();
            let hz1 = (f_min + t1 * (f_max - f_min)).exp();

            let k0 = ((hz0 / bin_hz).floor() as usize).clamp(1, FFT_SIZE / 2 - 1);
            let k1 = ((hz1 / bin_hz).ceil() as usize).clamp(k0 + 1, FFT_SIZE / 2);

            let mut max_mag = 0.0_f64;
            for k in k0..k1 {
                let mag = self.fft_buf[k].norm() * norm;
                if mag > max_mag {
                    max_mag = mag;
                }
            }
            let target_db = (linear_to_db(max_mag) as f32).clamp(-96.0, 6.0);
            // Fast attack, smooth decay ballistics
            let prev = self.bins_db[b];
            self.bins_db[b] = if target_db > prev {
                prev * 0.25 + target_db * 0.75
            } else {
                prev * 0.80 + target_db * 0.20
            };
        }
    }
}
