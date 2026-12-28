use prism_core::FilterType;
use std::f64::consts::PI;

/// 64-bit floating-point biquad filter using Transposed Direct Form II
/// for minimal quantization noise and high numerical stability at low frequencies
/// and high sample rates (44.1 kHz – 384 kHz).
#[derive(Debug, Clone, Copy)]
pub struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Default for Biquad {
    fn default() -> Self {
        Self::bypass()
    }
}

impl Biquad {
    pub const fn bypass() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    pub fn design(
        filter_type: FilterType,
        sample_rate: f64,
        freq_hz: f64,
        gain_db: f64,
        q: f64,
    ) -> Self {
        let mut filter = Self::bypass();
        filter.update_coefficients(filter_type, sample_rate, freq_hz, gain_db, q);
        filter
    }

    /// Update coefficients without clearing filter delay state (smooth real-time tweaks).
    pub fn update_coefficients(
        &mut self,
        filter_type: FilterType,
        sample_rate: f64,
        freq_hz: f64,
        gain_db: f64,
        q: f64,
    ) {
        let sr = sample_rate.max(8_000.0);
        let nyquist = sr * 0.495;
        let fc = freq_hz.clamp(10.0, nyquist);
        let q = q.clamp(0.1, 30.0);

        let w0 = 2.0 * PI * fc / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);
        let a = 10.0_f64.powf(gain_db / 40.0);

        let (b0, b1, b2, a0, a1, a2) = match filter_type {
            FilterType::Peaking => (
                1.0 + alpha * a,
                -2.0 * cos_w0,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cos_w0,
                1.0 - alpha / a,
            ),
            FilterType::LowShelf => {
                let sqrt_a = a.sqrt();
                let beta = sin_w0 / 2.0 * ((a + 1.0 / a) * (1.0 / q - 1.0) + 2.0).max(0.0).sqrt();
                let two_sqrt_a_alpha = if q <= 0.0 {
                    2.0 * sqrt_a * alpha
                } else {
                    // Standard RBJ shelf Q formulation: alpha = sin(w0)/(2*Q)
                    2.0 * sqrt_a * alpha
                };
                let _ = beta;
                (
                    a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0),
                    a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0),
                    (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            }
            FilterType::HighShelf => {
                let sqrt_a = a.sqrt();
                let two_sqrt_a_alpha = 2.0 * sqrt_a * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0),
                    a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos_w0),
                    (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            }
            FilterType::LowPass => (
                (1.0 - cos_w0) * 0.5,
                1.0 - cos_w0,
                (1.0 - cos_w0) * 0.5,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            ),
            FilterType::HighPass => (
                (1.0 + cos_w0) * 0.5,
                -(1.0 + cos_w0),
                (1.0 + cos_w0) * 0.5,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            ),
            FilterType::BandPass => (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos_w0, 1.0 - alpha),
            FilterType::Notch => (
                1.0,
                -2.0 * cos_w0,
                1.0,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            ),
            FilterType::AllPass => (
                1.0 - alpha,
                -2.0 * cos_w0,
                1.0 + alpha,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            ),
        };

        if a0.abs() > 1e-18 {
            let inv_a0 = 1.0 / a0;
            self.b0 = b0 * inv_a0;
            self.b1 = b1 * inv_a0;
            self.b2 = b2 * inv_a0;
            self.a1 = a1 * inv_a0;
            self.a2 = a2 * inv_a0;
        }
    }

    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    #[inline(always)]
    pub fn process_sample(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        let mut z1 = self.b1 * x - self.a1 * y + self.z2;
        let mut z2 = self.b2 * x - self.a2 * y;
        // Flush subnormals to prevent CPU spikes on silence.
        if z1.abs() < 1e-25 {
            z1 = 0.0;
        }
        if z2.abs() < 1e-25 {
            z2 = 0.0;
        }
        self.z1 = z1;
        self.z2 = z2;
        y
    }

    /// Exact analytical magnitude response in dB at `freq_hz`.
    pub fn magnitude_db(&self, freq_hz: f64, sample_rate: f64) -> f64 {
        let w = 2.0 * PI * freq_hz / sample_rate.max(8_000.0);
        let cos_w = w.cos();
        let sin_w = w.sin();
        let cos_2w = (2.0 * w).cos();
        let sin_2w = (2.0 * w).sin();

        let num_re = self.b0 + self.b1 * cos_w + self.b2 * cos_2w;
        let num_im = -(self.b1 * sin_w + self.b2 * sin_2w);
        let den_re = 1.0 + self.a1 * cos_w + self.a2 * cos_2w;
        let den_im = -(self.a1 * sin_w + self.a2 * sin_2w);

        let num_mag_sq = num_re * num_re + num_im * num_im;
        let den_mag_sq = (den_re * den_re + den_im * den_im).max(1e-30);
        10.0 * (num_mag_sq / den_mag_sq).max(1e-30).log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaking_filter_matches_target_gain_at_center_freq() {
        let bq = Biquad::design(FilterType::Peaking, 48_000.0, 1000.0, 6.0, 1.414);
        let at_fc = bq.magnitude_db(1000.0, 48_000.0);
        let at_dc = bq.magnitude_db(20.0, 48_000.0);
        assert!((at_fc - 6.0).abs() < 0.02, "expected +6 dB, got {at_fc}");
        assert!(at_dc.abs() < 0.1, "expected ~0 dB at 20 Hz, got {at_dc}");
    }

    #[test]
    fn lowpass_attenuates_high_frequencies() {
        let bq = Biquad::design(FilterType::LowPass, 48_000.0, 100.0, 0.0, 0.7071);
        assert!(bq.magnitude_db(20.0, 48_000.0).abs() < 0.2);
        assert!((bq.magnitude_db(100.0, 48_000.0) - (-3.01)).abs() < 0.2);
        assert!(bq.magnitude_db(1000.0, 48_000.0) < -38.0);
    }
}
