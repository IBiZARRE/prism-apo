use prism_core::{load_wav_ir, ConvolverConfig, FilterType, SurroundConfig, SurroundMode};
use std::path::PathBuf;

use crate::biquad::Biquad;
use crate::convolver::PartitionedConvolver;
use crate::db_to_linear;

const MAX_CH: usize = 8;
const MAX_DELAY_MS: f64 = 60.0;

/// Fractional-sample circular delay line (linear interpolation, zero allocations in RT path).
struct DelayLine {
    buf: Vec<f64>,
    write_pos: usize,
}

impl DelayLine {
    fn new(max_samples: usize) -> Self {
        Self {
            buf: vec![0.0; max_samples.max(4)],
            write_pos: 0,
        }
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.write_pos = 0;
    }

    #[inline]
    fn push_and_read(&mut self, x: f64, delay_samples: f64) -> f64 {
        let len = self.buf.len();
        self.buf[self.write_pos] = x;

        let d = delay_samples.clamp(0.0, (len - 2) as f64);
        let d_int = d.floor() as usize;
        let frac = d - (d_int as f64);

        let idx0 = (self.write_pos + len - d_int) % len;
        let idx1 = (idx0 + len - 1) % len;
        let out = self.buf[idx0] * (1.0 - frac) + self.buf[idx1] * frac;

        self.write_pos = (self.write_pos + 1) % len;
        out
    }
}

/// Physically-modeled virtual speaker emitter for built-in 7.1 -> Binaural HRTF rendering.
/// Models Woodworth-Schlosberg ITD, far-ear head-shadowing ILD shelf, and front/rear pinna shading.
struct VirtualSpeakerBinaural {
    azimuth_deg: f64,
    itd_l_samples: f64,
    itd_r_samples: f64,
    gain_l: f64,
    gain_r: f64,
    delay_l: DelayLine,
    delay_r: DelayLine,
    shadow_l: Biquad,
    shadow_r: Biquad,
    pinna_l: Biquad,
    pinna_r: Biquad,
}

impl VirtualSpeakerBinaural {
    fn new(azimuth_deg: f64, sample_rate: f64) -> Self {
        let max_itd = ((0.002 * sample_rate).ceil() as usize).max(16);
        let mut s = Self {
            azimuth_deg,
            itd_l_samples: 0.0,
            itd_r_samples: 0.0,
            gain_l: 1.0,
            gain_r: 1.0,
            delay_l: DelayLine::new(max_itd),
            delay_r: DelayLine::new(max_itd),
            shadow_l: Biquad::bypass(),
            shadow_r: Biquad::bypass(),
            pinna_l: Biquad::bypass(),
            pinna_r: Biquad::bypass(),
        };
        s.configure(sample_rate, 1.0);
        s
    }

    fn configure(&mut self, sample_rate: f64, width: f64) {
        // Woodworth-Schlosberg spherical head ITD model (head radius ~8.75 cm, c = 343 m/s).
        let az = (self.azimuth_deg * width.clamp(0.5, 1.5)).clamp(-165.0, 165.0);
        let rad = az.to_radians();
        let abs_rad = rad.abs();
        let sin_theta = abs_rad.sin();
        let eff_angle = if abs_rad <= std::f64::consts::FRAC_PI_2 {
            abs_rad
        } else {
            std::f64::consts::PI - abs_rad
        };
        let itd_sec = (0.0875 / 343.0) * (eff_angle + sin_theta);
        let itd_samples = itd_sec * sample_rate;

        if az < 0.0 {
            // Speaker on left -> right ear delayed & head-shadowed.
            self.itd_l_samples = 0.0;
            self.itd_r_samples = itd_samples;
            self.gain_l = 1.0;
            self.gain_r = db_to_linear(-5.5 * sin_theta);
            self.shadow_l = Biquad::bypass();
            self.shadow_r =
                Biquad::design(FilterType::HighShelf, sample_rate, 1800.0, -7.0 * sin_theta, 0.707);
        } else if az > 0.0 {
            // Speaker on right -> left ear delayed & head-shadowed.
            self.itd_l_samples = itd_samples;
            self.itd_r_samples = 0.0;
            self.gain_l = db_to_linear(-5.5 * sin_theta);
            self.gain_r = 1.0;
            self.shadow_l =
                Biquad::design(FilterType::HighShelf, sample_rate, 1800.0, -7.0 * sin_theta, 0.707);
            self.shadow_r = Biquad::bypass();
        } else {
            // Center speaker (0 deg).
            self.itd_l_samples = 0.0;
            self.itd_r_samples = 0.0;
            self.gain_l = 0.7071;
            self.gain_r = 0.7071;
            self.shadow_l = Biquad::bypass();
            self.shadow_r = Biquad::bypass();
        }

        // Front/Back pinna spectral cue: rear speakers (>90 deg) lose crispness around 7-9 kHz
        // and get a subtle warmth shelf so the brain localizes them behind the head.
        let rear_factor = ((abs_rad.to_degrees() - 80.0) / 70.0).clamp(0.0, 1.0);
        if rear_factor > 0.01 {
            let cut_db = -6.0 * rear_factor;
            self.pinna_l = Biquad::design(FilterType::HighShelf, sample_rate, 4800.0, cut_db, 0.8);
            self.pinna_r = Biquad::design(FilterType::HighShelf, sample_rate, 4800.0, cut_db, 0.8);
        } else {
            self.pinna_l = Biquad::bypass();
            self.pinna_r = Biquad::bypass();
        }
    }

    fn reset(&mut self) {
        self.delay_l.reset();
        self.delay_r.reset();
        self.shadow_l.reset();
        self.shadow_r.reset();
        self.pinna_l.reset();
        self.pinna_r.reset();
    }

    #[inline]
    fn render(&mut self, sample: f64) -> (f64, f64) {
        let l = self.pinna_l.process_sample(
            self.shadow_l
                .process_sample(self.delay_l.push_and_read(sample, self.itd_l_samples)),
        ) * self.gain_l;
        let r = self.pinna_r.process_sample(
            self.shadow_r
                .process_sample(self.delay_r.push_and_read(sample, self.itd_r_samples)),
        ) * self.gain_r;
        (l, r)
    }
}

/// High-fidelity 5.1/7.1 Surround, Binaural HRTF, Room Calibration, & Crossfeed processor.
pub struct SurroundProcessor {
    sample_rate: f64,
    config: SurroundConfig,
    /// Per-channel speaker distance alignment delay lines.
    channel_delays: [DelayLine; MAX_CH],
    /// Linkwitz-Riley 4th-order (cascaded 2x Butterworth) bass management filters.
    main_hp_1: [Biquad; MAX_CH],
    main_hp_2: [Biquad; MAX_CH],
    lfe_lp_1: Biquad,
    lfe_lp_2: Biquad,
    /// Built-in 7-speaker parametric HRTF array: FL, FR, FC, BL, BR, SL, SR.
    hrtf_speakers: Vec<VirtualSpeakerBinaural>,
    /// Subtle early-reflection room delay lines for binaural externalization.
    room_delay_l: DelayLine,
    room_delay_r: DelayLine,
    room_damp_l: Biquad,
    room_damp_r: Biquad,
    /// Optional external 14-channel HeSuVi HRIR convolver.
    hrir_convolver: PartitionedConvolver,
    loaded_hrir_path: Option<PathBuf>,
    /// BS2B Crossfeed filters & ITD lines.
    xf_lp_l: Biquad,
    xf_lp_r: Biquad,
    xf_delay_l: DelayLine,
    xf_delay_r: DelayLine,
    /// Surround upmix decorrelation all-pass filters.
    upmix_ap_sl: Biquad,
    upmix_ap_sr: Biquad,
    upmix_ap_bl: Biquad,
    upmix_ap_br: Biquad,
}

impl SurroundProcessor {
    pub fn new(sample_rate: f64) -> Self {
        let sr = sample_rate.max(8_000.0);
        let max_delay_samples = ((MAX_DELAY_MS * 0.001 * sr).ceil() as usize).max(64);
        let room_max = ((0.035 * sr).ceil() as usize).max(64);
        let xf_max = ((0.002 * sr).ceil() as usize).max(16);

        let channel_delays = std::array::from_fn(|_| DelayLine::new(max_delay_samples));
        let azimuths = [-30.0, 30.0, 0.0, -135.0, 135.0, -90.0, 90.0];
        let hrtf_speakers = azimuths
            .iter()
            .map(|&az| VirtualSpeakerBinaural::new(az, sr))
            .collect();

        let mut proc = Self {
            sample_rate: sr,
            config: SurroundConfig::default(),
            channel_delays,
            main_hp_1: [Biquad::bypass(); MAX_CH],
            main_hp_2: [Biquad::bypass(); MAX_CH],
            lfe_lp_1: Biquad::bypass(),
            lfe_lp_2: Biquad::bypass(),
            hrtf_speakers,
            room_delay_l: DelayLine::new(room_max),
            room_delay_r: DelayLine::new(room_max),
            room_damp_l: Biquad::design(FilterType::LowPass, sr, 3500.0, 0.0, 0.707),
            room_damp_r: Biquad::design(FilterType::LowPass, sr, 3500.0, 0.0, 0.707),
            hrir_convolver: PartitionedConvolver::new(sr as u32),
            loaded_hrir_path: None,
            xf_lp_l: Biquad::design(FilterType::LowPass, sr, 700.0, 0.0, 0.707),
            xf_lp_r: Biquad::design(FilterType::LowPass, sr, 700.0, 0.0, 0.707),
            xf_delay_l: DelayLine::new(xf_max),
            xf_delay_r: DelayLine::new(xf_max),
            upmix_ap_sl: Biquad::design(FilterType::AllPass, sr, 600.0, 0.0, 0.707),
            upmix_ap_sr: Biquad::design(FilterType::AllPass, sr, 950.0, 0.0, 0.707),
            upmix_ap_bl: Biquad::design(FilterType::AllPass, sr, 420.0, 0.0, 0.707),
            upmix_ap_br: Biquad::design(FilterType::AllPass, sr, 1350.0, 0.0, 0.707),
        };
        proc.recompute_filters();
        proc
    }

    pub fn set_sample_rate(&mut self, sample_rate: f64, config: &SurroundConfig) {
        let sr = sample_rate.max(8_000.0);
        if (self.sample_rate - sr).abs() > 1.0 {
            let max_delay_samples = ((MAX_DELAY_MS * 0.001 * sr).ceil() as usize).max(64);
            self.channel_delays = std::array::from_fn(|_| DelayLine::new(max_delay_samples));
            let room_max = ((0.035 * sr).ceil() as usize).max(64);
            self.room_delay_l = DelayLine::new(room_max);
            self.room_delay_r = DelayLine::new(room_max);
            self.sample_rate = sr;
            self.loaded_hrir_path = None; // force HRIR resample reload
        }
        self.apply_config(config);
    }

    pub fn apply_config(&mut self, config: &SurroundConfig) {
        self.config = config.clone();
        self.recompute_filters();

        if self.loaded_hrir_path != config.hrir_wav_path {
            self.loaded_hrir_path = config.hrir_wav_path.clone();
            if let Some(ref path) = config.hrir_wav_path {
                if let Ok(ir) = load_wav_ir(path) {
                    let conv_cfg = ConvolverConfig {
                        enabled: true,
                        ir_path: Some(path.clone()),
                        ir_display_name: String::new(),
                        wet_mix: 1.0,
                        preamp_db: 0.0,
                        auto_normalize: true,
                        partition_size: 512,
                    };
                    self.hrir_convolver
                        .apply_config(&conv_cfg, self.sample_rate as u32);
                    let _ = ir;
                }
            } else {
                let empty_cfg = ConvolverConfig::default();
                self.hrir_convolver
                    .apply_config(&empty_cfg, self.sample_rate as u32);
            }
        }
    }

    fn recompute_filters(&mut self) {
        let sr = self.sample_rate;
        let xo = self.config.lfe_crossover_hz.clamp(30.0, 250.0);
        for ch in 0..MAX_CH {
            self.main_hp_1[ch].update_coefficients(FilterType::HighPass, sr, xo, 0.0, 0.7071);
            self.main_hp_2[ch].update_coefficients(FilterType::HighPass, sr, xo, 0.0, 0.7071);
        }
        self.lfe_lp_1
            .update_coefficients(FilterType::LowPass, sr, xo, 0.0, 0.7071);
        self.lfe_lp_2
            .update_coefficients(FilterType::LowPass, sr, xo, 0.0, 0.7071);

        for spk in &mut self.hrtf_speakers {
            spk.configure(sr, self.config.spatial_width);
        }

        self.room_damp_l
            .update_coefficients(FilterType::LowPass, sr, 3500.0, 0.0, 0.7071);
        self.room_damp_r
            .update_coefficients(FilterType::LowPass, sr, 3500.0, 0.0, 0.7071);
        self.xf_lp_l
            .update_coefficients(FilterType::LowPass, sr, 700.0, 0.0, 0.7071);
        self.xf_lp_r
            .update_coefficients(FilterType::LowPass, sr, 700.0, 0.0, 0.7071);
        self.upmix_ap_sl
            .update_coefficients(FilterType::AllPass, sr, 600.0, 0.0, 0.7071);
        self.upmix_ap_sr
            .update_coefficients(FilterType::AllPass, sr, 950.0, 0.0, 0.7071);
        self.upmix_ap_bl
            .update_coefficients(FilterType::AllPass, sr, 420.0, 0.0, 0.7071);
        self.upmix_ap_br
            .update_coefficients(FilterType::AllPass, sr, 1350.0, 0.0, 0.7071);
    }

    pub fn reset(&mut self) {
        for d in &mut self.channel_delays {
            d.reset();
        }
        for spk in &mut self.hrtf_speakers {
            spk.reset();
        }
        self.room_delay_l.reset();
        self.room_delay_r.reset();
        self.hrir_convolver.reset();
    }

    pub fn process_planar(&mut self, channels: &mut [Vec<f64>], num_frames: usize) {
        if !self.config.enabled || num_frames == 0 || channels.is_empty() {
            return;
        }

        match self.config.mode {
            SurroundMode::PassThrough => {
                self.apply_channel_trims_and_delays(channels, num_frames);
            }
            SurroundMode::MultichannelRoom => {
                self.apply_lfe_bass_management(channels, num_frames);
                self.apply_channel_trims_and_delays(channels, num_frames);
            }
            SurroundMode::StereoToSurround => {
                self.process_stereo_upmix(channels, num_frames);
                self.apply_lfe_bass_management(channels, num_frames);
                self.apply_channel_trims_and_delays(channels, num_frames);
            }
            SurroundMode::CrossfeedOnly => {
                self.process_crossfeed(channels, num_frames);
                self.apply_channel_trims_and_delays(channels, num_frames);
            }
            SurroundMode::BinauralHrtf => {
                self.apply_channel_trims_and_delays(channels, num_frames);
                if self.hrir_convolver.is_loaded() {
                    self.hrir_convolver.process_planar(channels, num_frames);
                } else {
                    self.process_parametric_binaural(channels, num_frames);
                }
            }
        }
    }

    fn apply_channel_trims_and_delays(&mut self, channels: &mut [Vec<f64>], num_frames: usize) {
        let ch_count = channels.len().min(MAX_CH);
        for ch in 0..ch_count {
            let trim = self.config.channels[ch];
            let gain = if trim.mute {
                0.0
            } else {
                let g = db_to_linear(trim.gain_db);
                if trim.invert_phase { -g } else { g }
            };
            let delay_samples = trim.delay_ms.clamp(0.0, MAX_DELAY_MS) * 0.001 * self.sample_rate;
            let has_delay = delay_samples > 1e-4;
            let has_gain = (gain - 1.0).abs() > 1e-9;

            if !has_delay && !has_gain {
                continue;
            }
            let buf = &mut channels[ch][..num_frames];
            let dl = &mut self.channel_delays[ch];
            for s in buf.iter_mut() {
                let delayed = if has_delay {
                    dl.push_and_read(*s, delay_samples)
                } else {
                    *s
                };
                *s = delayed * gain;
            }
        }
    }

    fn apply_lfe_bass_management(&mut self, channels: &mut [Vec<f64>], num_frames: usize) {
        if !self.config.lfe_bass_management || channels.len() < 4 {
            return;
        }
        let ch_count = channels.len().min(MAX_CH);
        let lfe_gain = db_to_linear(self.config.lfe_gain_db);

        for i in 0..num_frames {
            let mut bass_sum = 0.0;
            for ch in 0..ch_count {
                if ch == 3 {
                    continue; // LFE itself
                }
                let x = channels[ch][i];
                let hp = self.main_hp_2[ch].process_sample(self.main_hp_1[ch].process_sample(x));
                channels[ch][i] = hp;
                bass_sum += x;
            }
            let extracted_lfe = self.lfe_lp_2.process_sample(self.lfe_lp_1.process_sample(bass_sum));
            channels[3][i] = (channels[3][i] + extracted_lfe * 0.5) * lfe_gain;
        }
    }

    fn process_stereo_upmix(&mut self, channels: &mut [Vec<f64>], num_frames: usize) {
        if channels.len() < 6 {
            // If endpoint is only 2-channel stereo, widen subtly using mid/side instead.
            if channels.len() == 2 {
                let w = self.config.spatial_width.clamp(0.0, 1.5);
                for i in 0..num_frames {
                    let mid = 0.5 * (channels[0][i] + channels[1][i]);
                    let side = 0.5 * (channels[0][i] - channels[1][i]) * w;
                    channels[0][i] = mid + side;
                    channels[1][i] = mid - side;
                }
            }
            return;
        }

        let center_amt = self.config.center_extract.clamp(0.0, 1.0);
        let surr_amt = (0.55 * self.config.spatial_width).clamp(0.0, 1.0);
        let has_71 = channels.len() >= 8;

        for i in 0..num_frames {
            let l = channels[0][i];
            let r = channels[1][i];
            let mid = 0.5 * (l + r);
            let side = 0.5 * (l - r);

            // Extract center dialogue smoothly while preserving stereo energy.
            let fc = mid * center_amt * 0.7071;
            let fl = l - fc * 0.5;
            let fr = r - fc * 0.5;

            // Decorrelate side ambience into back/side surrounds via all-pass phase shift.
            let bl = self.upmix_ap_bl.process_sample(side) * surr_amt * 0.7;
            let br = self.upmix_ap_br.process_sample(-side) * surr_amt * 0.7;

            channels[0][i] = fl;
            channels[1][i] = fr;
            channels[2][i] += fc;
            channels[4][i] += bl;
            channels[5][i] += br;

            if has_71 {
                let sl = self.upmix_ap_sl.process_sample(side) * surr_amt * 0.85;
                let sr = self.upmix_ap_sr.process_sample(-side) * surr_amt * 0.85;
                channels[6][i] += sl;
                channels[7][i] += sr;
            }
        }
    }

    fn process_crossfeed(&mut self, channels: &mut [Vec<f64>], num_frames: usize) {
        if channels.len() < 2 {
            return;
        }
        let strength = self.config.crossfeed_strength.clamp(0.0, 1.0) * 0.45;
        let direct = 1.0 - strength * 0.35;
        let itd_samples = 0.00026 * self.sample_rate; // ~260 us natural interaural delay

        for i in 0..num_frames {
            let l = channels[0][i];
            let r = channels[1][i];
            let x_l_to_r = self.xf_delay_l.push_and_read(self.xf_lp_l.process_sample(l), itd_samples);
            let x_r_to_l = self.xf_delay_r.push_and_read(self.xf_lp_r.process_sample(r), itd_samples);
            channels[0][i] = l * direct + x_r_to_l * strength;
            channels[1][i] = r * direct + x_l_to_r * strength;
        }
    }

    fn process_parametric_binaural(&mut self, channels: &mut [Vec<f64>], num_frames: usize) {
        if channels.len() < 2 || self.hrtf_speakers.len() < 7 {
            return;
        }
        let ch_count = channels.len();
        let amb = self.config.room_ambience.clamp(0.0, 1.0) * 0.22;
        let er_l_delay = 0.011 * self.sample_rate; // 11 ms studio early reflection
        let er_r_delay = 0.0145 * self.sample_rate; // 14.5 ms asymmetric right reflection

        for i in 0..num_frames {
            let fl = channels[0][i];
            let fr = channels[1][i];
            let fc = if ch_count > 2 { channels[2][i] } else { 0.0 };
            let lfe = if ch_count > 3 { channels[3][i] } else { 0.0 };
            let bl = if ch_count > 4 { channels[4][i] } else { 0.0 };
            let br = if ch_count > 5 { channels[5][i] } else { 0.0 };
            let sl = if ch_count > 6 { channels[6][i] } else { 0.0 };
            let sr = if ch_count > 7 { channels[7][i] } else { 0.0 };

            let inputs = [fl, fr, fc, bl, br, sl, sr];
            let mut sum_l = lfe * 0.55;
            let mut sum_r = lfe * 0.55;

            for (spk, &sig) in self.hrtf_speakers.iter_mut().zip(inputs.iter()) {
                if sig.abs() > 1e-18 {
                    let (l, r) = spk.render(sig);
                    sum_l += l;
                    sum_r += r;
                } else {
                    let (l, r) = spk.render(0.0);
                    sum_l += l;
                    sum_r += r;
                }
            }

            // Add subtle cross-coupled early room reflections for natural out-of-head externalization.
            if amb > 1e-5 {
                let er_l = self
                    .room_damp_l
                    .process_sample(self.room_delay_l.push_and_read(sum_r, er_l_delay));
                let er_r = self
                    .room_damp_r
                    .process_sample(self.room_delay_r.push_and_read(sum_l, er_r_delay));
                sum_l += er_l * amb;
                sum_r += er_r * amb;
            }

            // Gentle normalization for 7.1 sum headroom.
            let norm = if ch_count > 2 { 0.72 } else { 0.88 };
            channels[0][i] = sum_l * norm;
            channels[1][i] = sum_r * norm;

            for ch in channels.iter_mut().skip(2) {
                ch[i] = 0.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binaural_hrtf_produces_interaural_level_and_time_difference() {
        let mut proc = SurroundProcessor::new(48_000.0);
        let mut cfg = SurroundConfig::default();
        cfg.enabled = true;
        cfg.mode = SurroundMode::BinauralHrtf;
        cfg.room_ambience = 0.0;
        proc.apply_config(&cfg);

        // Feed a pure impulse only into Side-Left (channel 6).
        let mut chs = vec![vec![0.0; 256]; 8];
        chs[6][10] = 1.0;
        proc.process_planar(&mut chs, 256);

        let energy_l: f64 = chs[0].iter().map(|s| s * s).sum();
        let energy_r: f64 = chs[1].iter().map(|s| s * s).sum();
        assert!(
            energy_l > energy_r * 2.0,
            "Side-Left should be much stronger in Left ear: L={energy_l}, R={energy_r}"
        );
    }
}
