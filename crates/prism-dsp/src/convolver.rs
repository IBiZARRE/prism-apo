use prism_core::{load_wav_ir, resample_channels, ConvolverConfig, ImpulseResponse};
use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::path::PathBuf;
use std::sync::Arc;

use crate::db_to_linear;

/// Single-channel uniformly partitioned overlap-save FFT convolver (64-bit precision).
struct SinglePartitionConvolver {
    block_size: usize,
    fft_size: usize,
    num_partitions: usize,
    ir_spectra: Vec<Vec<Complex<f64>>>,
    fdl: Vec<Vec<Complex<f64>>>,
    fdl_pos: usize,
    input_history: Vec<f64>,
    input_fill: usize,
    output_block: Vec<f64>,
    output_pos: usize,
    fft_buf: Vec<Complex<f64>>,
    acc_buf: Vec<Complex<f64>>,
    fft_fwd: Arc<dyn Fft<f64>>,
    fft_inv: Arc<dyn Fft<f64>>,
}

impl SinglePartitionConvolver {
    fn new(ir: &[f64], block_size: usize) -> Self {
        let block_size = block_size.next_power_of_two().clamp(64, 4096);
        let fft_size = block_size * 2;
        let mut planner = FftPlanner::<f64>::new();
        let fft_fwd = planner.plan_fft_forward(fft_size);
        let fft_inv = planner.plan_fft_inverse(fft_size);

        let num_partitions = ir.len().div_ceil(block_size).max(1);
        let mut ir_spectra = Vec::with_capacity(num_partitions);
        let inv_fft_scale = 1.0 / (fft_size as f64);

        for p in 0..num_partitions {
            let mut buf = vec![Complex::new(0.0, 0.0); fft_size];
            let start = p * block_size;
            let end = (start + block_size).min(ir.len());
            for (i, &sample) in ir[start..end].iter().enumerate() {
                buf[i] = Complex::new(sample * inv_fft_scale, 0.0);
            }
            fft_fwd.process(&mut buf);
            ir_spectra.push(buf);
        }

        let fdl = vec![vec![Complex::new(0.0, 0.0); fft_size]; num_partitions];

        Self {
            block_size,
            fft_size,
            num_partitions,
            ir_spectra,
            fdl,
            fdl_pos: 0,
            input_history: vec![0.0; fft_size],
            input_fill: 0,
            output_block: vec![0.0; block_size],
            output_pos: 0,
            fft_buf: vec![Complex::new(0.0, 0.0); fft_size],
            acc_buf: vec![Complex::new(0.0, 0.0); fft_size],
            fft_fwd,
            fft_inv,
        }
    }

    fn reset(&mut self) {
        for slot in &mut self.fdl {
            slot.fill(Complex::new(0.0, 0.0));
        }
        self.fdl_pos = 0;
        self.input_history.fill(0.0);
        self.input_fill = 0;
        self.output_block.fill(0.0);
        self.output_pos = 0;
    }

    #[inline]
    fn process_sample(&mut self, x: f64) -> f64 {
        let out = self.output_block[self.output_pos];
        self.input_history[self.block_size + self.input_fill] = x;
        self.input_fill += 1;
        self.output_pos += 1;

        if self.input_fill >= self.block_size {
            self.process_block();
            // Shift second half into first half for overlap-save.
            self.input_history.copy_within(self.block_size..self.fft_size, 0);
            self.input_fill = 0;
            self.output_pos = 0;
        }
        out
    }

    fn process_block(&mut self) {
        for i in 0..self.fft_size {
            self.fft_buf[i] = Complex::new(self.input_history[i], 0.0);
        }
        self.fft_fwd.process(&mut self.fft_buf);

        self.fdl[self.fdl_pos].copy_from_slice(&self.fft_buf);
        self.acc_buf.fill(Complex::new(0.0, 0.0));

        for p in 0..self.num_partitions {
            let idx = (self.fdl_pos + self.num_partitions - p) % self.num_partitions;
            let x_spec = &self.fdl[idx];
            let h_spec = &self.ir_spectra[p];
            for k in 0..self.fft_size {
                self.acc_buf[k] += x_spec[k] * h_spec[k];
            }
        }

        self.fft_inv.process(&mut self.acc_buf);
        // Valid overlap-save samples reside in the second half [block_size..fft_size].
        for i in 0..self.block_size {
            self.output_block[i] = self.acc_buf[self.block_size + i].re;
        }

        self.fdl_pos = (self.fdl_pos + 1) % self.num_partitions;
    }
}

enum ConvolverRouting {
    None,
    /// Independent per-channel IR (1-ch mono, 2-ch stereo, or 6/8-ch REW multichannel).
    Direct(Vec<SinglePartitionConvolver>),
    /// 4-channel True Stereo matrix: [LL, LR, RL, RR].
    TrueStereo {
        ll: SinglePartitionConvolver,
        lr: SinglePartitionConvolver,
        rl: SinglePartitionConvolver,
        rr: SinglePartitionConvolver,
    },
    /// 14-channel HeSuVi 7.1 -> Binaural HRIR:
    /// Order: FL->L, FL->R, SL->L, SL->R, BL->L, BL->R, FC->L, FC->R,
    ///        FR->R, FR->L, SR->R, SR->L, BR->R, BR->L.
    HeSuVi14(Vec<SinglePartitionConvolver>),
}

/// Multi-mode high-fidelity FFT Convolver supporting room correction, headphone IRs,
/// True Stereo 4-ch IRs, and 14-channel HeSuVi 7.1 binaural HRIRs.
pub struct PartitionedConvolver {
    sample_rate: u32,
    enabled: bool,
    wet_mix: f64,
    preamp_linear: f64,
    loaded_path: Option<PathBuf>,
    loaded_partition_size: usize,
    loaded_auto_norm: bool,
    routing: ConvolverRouting,
    scratch_l: Vec<f64>,
    scratch_r: Vec<f64>,
}

impl PartitionedConvolver {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(8_000),
            enabled: false,
            wet_mix: 1.0,
            preamp_linear: 1.0,
            loaded_path: None,
            loaded_partition_size: 512,
            loaded_auto_norm: true,
            routing: ConvolverRouting::None,
            scratch_l: Vec::new(),
            scratch_r: Vec::new(),
        }
    }

    pub fn load_impulse_response(
        &mut self,
        ir: &ImpulseResponse,
        partition_size: usize,
        auto_normalize: bool,
    ) {
        let mut resampled = resample_channels(ir, self.sample_rate);
        if auto_normalize {
            resampled.normalize_energy();
        }
        let n_ch = resampled.num_channels();
        self.routing = match n_ch {
            0 => ConvolverRouting::None,
            4 => ConvolverRouting::TrueStereo {
                ll: SinglePartitionConvolver::new(&resampled.channels[0], partition_size),
                lr: SinglePartitionConvolver::new(&resampled.channels[1], partition_size),
                rl: SinglePartitionConvolver::new(&resampled.channels[2], partition_size),
                rr: SinglePartitionConvolver::new(&resampled.channels[3], partition_size),
            },
            14 => ConvolverRouting::HeSuVi14(
                resampled
                    .channels
                    .iter()
                    .map(|c| SinglePartitionConvolver::new(c, partition_size))
                    .collect(),
            ),
            _ => ConvolverRouting::Direct(
                resampled
                    .channels
                    .iter()
                    .map(|c| SinglePartitionConvolver::new(c, partition_size))
                    .collect(),
            ),
        };
    }

    pub fn is_loaded(&self) -> bool {
        !matches!(self.routing, ConvolverRouting::None)
    }

    pub fn apply_config(&mut self, config: &ConvolverConfig, sample_rate: u32) {
        self.enabled = config.enabled;
        self.wet_mix = config.wet_mix.clamp(0.0, 1.0);
        self.preamp_linear = db_to_linear(config.preamp_db);

        let needs_reload = self.sample_rate != sample_rate
            || self.loaded_path != config.ir_path
            || self.loaded_partition_size != config.partition_size
            || self.loaded_auto_norm != config.auto_normalize;

        self.sample_rate = sample_rate.max(8_000);

        if needs_reload {
            self.loaded_path = config.ir_path.clone();
            self.loaded_partition_size = config.partition_size;
            self.loaded_auto_norm = config.auto_normalize;

            if let Some(ref path) = config.ir_path {
                match load_wav_ir(path) {
                    Ok(ir) => {
                        self.load_impulse_response(&ir, config.partition_size, config.auto_normalize);
                    }
                    Err(e) => {
                        tracing::warn!("Convolver failed to load IR {:?}: {}", path, e);
                        self.routing = ConvolverRouting::None;
                    }
                }
            } else {
                self.routing = ConvolverRouting::None;
            }
        }
    }

    pub fn reset(&mut self) {
        match &mut self.routing {
            ConvolverRouting::None => {}
            ConvolverRouting::Direct(list) | ConvolverRouting::HeSuVi14(list) => {
                for c in list {
                    c.reset();
                }
            }
            ConvolverRouting::TrueStereo { ll, lr, rl, rr } => {
                ll.reset();
                lr.reset();
                rl.reset();
                rr.reset();
            }
        }
    }

    pub fn process_planar(&mut self, channels: &mut [Vec<f64>], num_frames: usize) {
        if !self.enabled || num_frames == 0 || channels.is_empty() {
            return;
        }
        let wet = self.wet_mix;
        let dry = 1.0 - wet;
        let preamp = self.preamp_linear;

        match &mut self.routing {
            ConvolverRouting::None => {}
            ConvolverRouting::Direct(convs) => {
                let ir_ch = convs.len();
                if ir_ch == 0 {
                    return;
                }
                for (ch_idx, ch_buf) in channels.iter_mut().enumerate() {
                    let conv = &mut convs[ch_idx % ir_ch];
                    for sample in ch_buf[..num_frames].iter_mut() {
                        let x = *sample;
                        let y = conv.process_sample(x * preamp);
                        *sample = x * dry + y * wet;
                    }
                }
            }
            ConvolverRouting::TrueStereo { ll, lr, rl, rr } => {
                if channels.len() < 2 {
                    return;
                }
                if self.scratch_l.len() < num_frames {
                    self.scratch_l.resize(num_frames, 0.0);
                    self.scratch_r.resize(num_frames, 0.0);
                }
                for i in 0..num_frames {
                    let l_in = channels[0][i] * preamp;
                    let r_in = channels[1][i] * preamp;
                    let out_l = ll.process_sample(l_in) + rl.process_sample(r_in);
                    let out_r = lr.process_sample(l_in) + rr.process_sample(r_in);
                    self.scratch_l[i] = channels[0][i] * dry + out_l * wet;
                    self.scratch_r[i] = channels[1][i] * dry + out_r * wet;
                }
                channels[0][..num_frames].copy_from_slice(&self.scratch_l[..num_frames]);
                channels[1][..num_frames].copy_from_slice(&self.scratch_r[..num_frames]);
            }
            ConvolverRouting::HeSuVi14(convs) => {
                if channels.len() < 2 || convs.len() < 14 {
                    return;
                }
                if self.scratch_l.len() < num_frames {
                    self.scratch_l.resize(num_frames, 0.0);
                    self.scratch_r.resize(num_frames, 0.0);
                }
                let ch_count = channels.len();
                for i in 0..num_frames {
                    let fl = channels[0][i] * preamp;
                    let fr = channels[1][i] * preamp;
                    let fc = if ch_count > 2 { channels[2][i] * preamp } else { 0.0 };
                    let lfe = if ch_count > 3 { channels[3][i] * preamp } else { 0.0 };
                    let bl = if ch_count > 4 { channels[4][i] * preamp } else { 0.0 };
                    let br = if ch_count > 5 { channels[5][i] * preamp } else { 0.0 };
                    let sl = if ch_count > 6 { channels[6][i] * preamp } else { bl * 0.5 };
                    let sr = if ch_count > 7 { channels[7][i] * preamp } else { br * 0.5 };

                    // Standard HeSuVi 14-channel HRIR mapping:
                    // 0:FL->L, 1:FL->R, 2:SL->L, 3:SL->R, 4:BL->L, 5:BL->R, 6:FC->L, 7:FC->R,
                    // 8:FR->R, 9:FR->L, 10:SR->R, 11:SR->L, 12:BR->R, 13:BR->L
                    let out_l = convs[0].process_sample(fl)
                        + convs[2].process_sample(sl)
                        + convs[4].process_sample(bl)
                        + convs[6].process_sample(fc)
                        + convs[9].process_sample(fr)
                        + convs[11].process_sample(sr)
                        + convs[13].process_sample(br)
                        + lfe * 0.5;

                    let out_r = convs[1].process_sample(fl)
                        + convs[3].process_sample(sl)
                        + convs[5].process_sample(bl)
                        + convs[7].process_sample(fc)
                        + convs[8].process_sample(fr)
                        + convs[10].process_sample(sr)
                        + convs[12].process_sample(br)
                        + lfe * 0.5;

                    self.scratch_l[i] = channels[0][i] * dry + out_l * wet;
                    self.scratch_r[i] = channels[1][i] * dry + out_r * wet;
                }
                channels[0][..num_frames].copy_from_slice(&self.scratch_l[..num_frames]);
                channels[1][..num_frames].copy_from_slice(&self.scratch_r[..num_frames]);
                // Silence discrete surround channels when downmixing 7.1 -> binaural headphones.
                for ch in channels.iter_mut().skip(2) {
                    ch[..num_frames].fill(0.0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirac_delta_ir_passes_signal_accurately() {
        let mut ir_samples = vec![0.0; 256];
        ir_samples[0] = 1.0;
        let ir = ImpulseResponse {
            sample_rate: 48_000,
            channels: vec![ir_samples.clone(), ir_samples],
        };

        let mut conv = PartitionedConvolver::new(48_000);
        conv.enabled = true;
        conv.wet_mix = 1.0;
        conv.preamp_linear = 1.0;
        conv.load_impulse_response(&ir, 64, false);

        // Process 256 frames (latency is 1 block = 64 samples).
        let input: Vec<f64> = (0..256).map(|i| (i as f64 * 0.1).sin()).collect();
        let mut chs = vec![input.clone(), input.clone()];
        conv.process_planar(&mut chs, 256);

        // After the 64-sample partition latency, output must match input accurately.
        for i in 64..256 {
            assert!(
                (chs[0][i] - input[i - 64]).abs() < 1e-6,
                "mismatch at {i}: got {}, expected {}",
                chs[0][i],
                input[i - 64]
            );
        }
    }
}
