use hound::{SampleFormat, WavReader};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum WavError {
    #[error("Failed to read WAV file: {0}")]
    Hound(#[from] hound::Error),
    #[error("Unsupported WAV format: {0}")]
    Unsupported(String),
    #[error("WAV impulse response is empty")]
    Empty,
}

/// Decoded multi-channel impulse response stored in 64-bit float precision.
/// Supports mono (1 ch), stereo (2 ch), True Stereo (4 ch), multichannel (6/8 ch),
/// and HeSuVi 7.1 binaural HRIRs (14 ch).
#[derive(Debug, Clone)]
pub struct ImpulseResponse {
    pub sample_rate: u32,
    pub channels: Vec<Vec<f64>>,
}

impl ImpulseResponse {
    pub fn num_channels(&self) -> usize {
        self.channels.len()
    }

    pub fn num_frames(&self) -> usize {
        self.channels.first().map_or(0, Vec::len)
    }

    /// Peak-normalize / energy-normalize so convolution doesn't unexpectedly blow up gain.
    /// Uses L2 energy across the loudest channel so broadband unity IRs preserve ~0 dB level.
    pub fn normalize_energy(&mut self) {
        let mut max_energy = 0.0_f64;
        for ch in &self.channels {
            let energy: f64 = ch.iter().map(|&s| s * s).sum::<f64>().sqrt();
            if energy > max_energy {
                max_energy = energy;
            }
        }
        if max_energy > 1e-9 {
            let inv = 1.0 / max_energy;
            for ch in &mut self.channels {
                for s in ch.iter_mut() {
                    *s *= inv;
                }
            }
        }
    }
}

/// Load a `.wav` impulse response from disk (16/24/32-bit PCM or 32-bit IEEE float).
pub fn load_wav_ir(path: &Path) -> Result<ImpulseResponse, WavError> {
    let mut reader = WavReader::open(path)?;
    let spec = reader.spec();
    let num_ch = spec.channels as usize;
    if num_ch == 0 {
        return Err(WavError::Unsupported("0 channels".into()));
    }

    let interleaved: Vec<f64> = match (spec.sample_format, spec.bits_per_sample) {
        (SampleFormat::Float, 32) => reader
            .samples::<f32>()
            .map(|s| s.map(f64::from))
            .collect::<Result<Vec<_>, _>>()?,
        (SampleFormat::Int, 16) => {
            let scale = 1.0 / 32768.0_f64;
            reader
                .samples::<i16>()
                .map(|s| s.map(|v| f64::from(v) * scale))
                .collect::<Result<Vec<_>, _>>()?
        }
        (SampleFormat::Int, 24) => {
            let scale = 1.0 / 8_388_608.0_f64;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| f64::from(v) * scale))
                .collect::<Result<Vec<_>, _>>()?
        }
        (SampleFormat::Int, 32) => {
            let scale = 1.0 / 2_147_483_648.0_f64;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| f64::from(v) * scale))
                .collect::<Result<Vec<_>, _>>()?
        }
        (fmt, bits) => {
            return Err(WavError::Unsupported(format!(
                "{fmt:?} {bits}-bit WAV is not supported"
            )));
        }
    };

    let frames = interleaved.len() / num_ch;
    if frames == 0 {
        return Err(WavError::Empty);
    }

    let mut channels = vec![Vec::with_capacity(frames); num_ch];
    for frame in 0..frames {
        let base = frame * num_ch;
        for ch in 0..num_ch {
            channels[ch].push(interleaved[base + ch]);
        }
    }

    Ok(ImpulseResponse {
        sample_rate: spec.sample_rate,
        channels,
    })
}

/// High-precision cubic Hermite resampler for matching IR/HRIR sample rates
/// (e.g., 44.1 kHz HeSuVi HRIRs on a 48 kHz or 96 kHz Windows audio endpoint).
pub fn resample_channels(ir: &ImpulseResponse, target_sample_rate: u32) -> ImpulseResponse {
    if ir.sample_rate == target_sample_rate || ir.sample_rate == 0 || target_sample_rate == 0 {
        return ir.clone();
    }

    let ratio = f64::from(ir.sample_rate) / f64::from(target_sample_rate);
    let src_len = ir.num_frames();
    let dst_len = ((src_len as f64) / ratio).round().max(1.0) as usize;
    // Preserve frequency-domain energy when changing sample rate.
    let energy_scale = ratio;

    let mut out_channels = Vec::with_capacity(ir.channels.len());
    for ch in &ir.channels {
        let mut dst = Vec::with_capacity(dst_len);
        for i in 0..dst_len {
            let pos = (i as f64) * ratio;
            let idx = pos.floor() as isize;
            let t = pos - (idx as f64);

            let sample_at = |k: isize| -> f64 {
                if k < 0 || (k as usize) >= src_len {
                    0.0
                } else {
                    ch[k as usize]
                }
            };

            let y0 = sample_at(idx - 1);
            let y1 = sample_at(idx);
            let y2 = sample_at(idx + 1);
            let y3 = sample_at(idx + 2);

            // Catmull-Rom / cubic Hermite interpolation
            let c0 = y1;
            let c1 = 0.5 * (y2 - y0);
            let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
            let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
            let val = ((c3 * t + c2) * t + c1) * t + c0;
            dst.push(val * energy_scale);
        }
        out_channels.push(dst);
    }

    ImpulseResponse {
        sample_rate: target_sample_rate,
        channels: out_channels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_impulse_preserving_length_ratio() {
        let mut dirac = vec![0.0; 441];
        dirac[10] = 1.0;
        let ir = ImpulseResponse {
            sample_rate: 44_100,
            channels: vec![dirac],
        };
        let resampled = resample_channels(&ir, 48_000);
        assert_eq!(resampled.sample_rate, 48_000);
        assert_eq!(resampled.num_frames(), 480);
        let sum: f64 = resampled.channels[0].iter().sum();
        assert!((sum - 1.0).abs() < 0.05, "DC gain sum was {sum}");
    }
}
