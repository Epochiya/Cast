//! DPDFNet (Ceva, https://github.com/ceva-ip/DPDFNet, code and weights Apache-2.0): DeepFilterNet2
//! with dual-path RNN blocks in the encoder. Cast uses the 48 kHz full-band ("hr") ONNX exports.
//!
//! The ONNX graph takes one STFT frame and a flat state vector and returns the enhanced frame and
//! the new state; features and normalisation are inside the graph. Around it, as in Ceva's own
//! `StreamEnhancer`: a causal STFT with a 960-sample Vorbis window and a 480-sample hop (10 ms),
//! and overlap-add (the Vorbis window squared sums to 1 at 50 % overlap).

use std::path::Path;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use tract_onnx::prelude::*;

use crate::denoise::Denoiser;
use crate::resample::DelayLine;
use crate::{Result, BLOCK_SIZE};

const WIN: usize = 2 * BLOCK_SIZE;
const BINS: usize = WIN / 2 + 1;

/// Delay the model adds at 48 kHz, in samples: 50 ms, measured with `cast bench`
/// (cross-correlation, 2026-12-10): the STFT's 10 ms hop plus 40 ms inside the model.
/// The max-reduction blend delays the dry signal by the same amount.
pub(crate) const DELAY_SAMPLES: usize = 5 * BLOCK_SIZE;

pub struct DpdfNet {
    model: TypedRunnableModel<TypedModel>,
    state: Tensor,
    window: [f32; WIN],
    /// The last `WIN` input samples.
    frame: [f32; WIN],
    /// Overlap-add buffer.
    ola: [f32; WIN],
    fft: Arc<dyn Fft<f32>>,
    ifft: Arc<dyn Fft<f32>>,
    buf: Vec<Complex32>,
    scratch: Vec<Complex32>,
    /// Share of the (delayed) input mixed back in: caps how far noise is turned down.
    floor: f32,
    dry: DelayLine,
}

fn vorbis_window() -> [f32; WIN] {
    let half = WIN as f64 / 2.0;
    std::array::from_fn(|n| {
        let s = (0.5 * std::f64::consts::PI * (n as f64 + 0.5) / half).sin();
        (0.5 * std::f64::consts::PI * s * s).sin() as f32
    })
}

impl DpdfNet {
    pub fn load(file: &Path) -> Result<Self> {
        if !file.is_file() {
            return Err(format!("model not found: {} (run models/fetch.ps1)", file.display()).into());
        }
        let onnx = tract_onnx::onnx();
        let proto = onnx.proto_model_for_path(file)?;
        let meta = |key: &str| -> Result<String> {
            proto
                .metadata_props
                .iter()
                .find(|p| p.key == key)
                .map(|p| p.value.clone())
                .ok_or_else(|| format!("{}: no \"{key}\" in the ONNX metadata", file.display()).into())
        };
        let floats = |s: String| -> Result<Vec<f32>> {
            s.split(',').filter(|v| !v.trim().is_empty()).map(|v| Ok(v.trim().parse::<f32>()?)).collect()
        };
        let state_size: usize = meta("state_size")?.trim().parse()?;
        let erb_size: usize = meta("erb_norm_state_size")?.trim().parse()?;
        let spec_size: usize = meta("spec_norm_state_size")?.trim().parse()?;
        let erb_init = floats(meta("erb_norm_init")?)?;
        let spec_init = floats(meta("spec_norm_init")?)?;
        if erb_size + spec_size > state_size || erb_init.is_empty() || spec_init.is_empty() {
            return Err(format!("{}: inconsistent state metadata", file.display()).into());
        }
        // As Ceva's runtime: zeros, then the two normalisation states' starting values.
        let mut init = vec![0.0f32; state_size];
        for (i, v) in init[..erb_size].iter_mut().enumerate() {
            *v = erb_init[i % erb_init.len()];
        }
        for (i, v) in init[erb_size..erb_size + spec_size].iter_mut().enumerate() {
            *v = spec_init[i % spec_init.len()];
        }

        let model = onnx
            .model_for_proto_model(&proto)?
            .with_input_fact(0, InferenceFact::dt_shape(f32::datum_type(), tvec!(1, 1, BINS, 2)))?
            .with_input_fact(1, InferenceFact::dt_shape(f32::datum_type(), tvec!(state_size)))?
            .into_optimized()?
            .into_runnable()?;

        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(WIN);
        let ifft = planner.plan_fft_inverse(WIN);
        let scratch_len = fft.get_inplace_scratch_len().max(ifft.get_inplace_scratch_len());
        let mut d = Self {
            model,
            state: tract_ndarray::Array1::from_vec(init).into_tensor(),
            window: vorbis_window(),
            frame: [0.0; WIN],
            ola: [0.0; WIN],
            fft,
            ifft,
            buf: vec![Complex32::default(); WIN],
            scratch: vec![Complex32::default(); scratch_len],
            floor: 0.0,
            dry: DelayLine::new(DELAY_SAMPLES),
        };
        // Check the graph's output shape once, so a wrong export fails at load, not mid-call.
        let mut probe = [0.0f32; BLOCK_SIZE];
        d.process(&mut probe)?;
        Ok(d)
    }
}

impl Denoiser for DpdfNet {
    fn process(&mut self, block: &mut [f32; BLOCK_SIZE]) -> Result<()> {
        self.frame.copy_within(BLOCK_SIZE.., 0);
        self.frame[BLOCK_SIZE..].copy_from_slice(block);

        // Analysis: window, FFT, keep the non-negative bins.
        for ((b, x), w) in self.buf.iter_mut().zip(&self.frame).zip(&self.window) {
            *b = Complex32::new(x * w, 0.0);
        }
        self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
        let mut spec = Tensor::zero::<f32>(&[1, 1, BINS, 2])?;
        for (pair, c) in spec.as_slice_mut::<f32>()?.as_chunks_mut::<2>().0.iter_mut().zip(&self.buf) {
            pair[0] = c.re;
            pair[1] = c.im;
        }

        let state = std::mem::replace(&mut self.state, Tensor::zero::<f32>(&[0])?);
        let mut out = self.model.run(tvec!(spec.into(), state.into()))?;
        if out.len() < 2 {
            return Err("DPDFNet: expected (spec, state) outputs".into());
        }
        self.state = out.remove(1).into_tensor();
        let enhanced = out[0].as_slice::<f32>()?;
        if enhanced.len() != BINS * 2 {
            return Err(format!("DPDFNet: output has {} values, expected {}", enhanced.len(), BINS * 2).into());
        }

        // Synthesis: Hermitian spectrum, inverse FFT, window, overlap-add.
        for (k, pair) in enhanced.as_chunks::<2>().0.iter().enumerate() {
            self.buf[k] = Complex32::new(pair[0], pair[1]);
        }
        self.buf[0].im = 0.0;
        self.buf[BINS - 1].im = 0.0;
        for k in BINS..WIN {
            self.buf[k] = self.buf[WIN - k].conj();
        }
        self.ifft.process_with_scratch(&mut self.buf, &mut self.scratch);
        let scale = 1.0 / WIN as f32;
        for ((o, c), w) in self.ola.iter_mut().zip(&self.buf).zip(&self.window) {
            *o += c.re * scale * w;
        }

        let floor = self.floor;
        for (s, wet) in block.iter_mut().zip(&self.ola[..BLOCK_SIZE]) {
            let dry = self.dry.push(*s);
            *s = wet + floor * (dry - wet);
        }
        self.ola.copy_within(BLOCK_SIZE.., 0);
        self.ola[BLOCK_SIZE..].fill(0.0);
        Ok(())
    }

    fn set_max_reduction(&mut self, db: f32) {
        self.floor = if db >= 100.0 { 0.0 } else { 10f32.powf(-db.max(0.0) / 20.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vorbis_window_overlap_adds_to_one() {
        let w = vorbis_window();
        for n in 0..BLOCK_SIZE {
            let sum = w[n] * w[n] + w[n + BLOCK_SIZE] * w[n + BLOCK_SIZE];
            assert!((sum - 1.0).abs() < 1e-5, "n {n}: {sum}");
        }
    }
}
