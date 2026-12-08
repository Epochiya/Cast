//! AI denoisers. All take 10 ms mono blocks at 48 kHz and work in place.

use std::fmt;
use std::path::Path;
use std::str::FromStr;

use df::tract::{DfParams, DfTract, RuntimeParams};
use ndarray::Array2;
use nnnoiseless::DenoiseState;

use crate::{Result, BLOCK_SIZE, SAMPLE_RATE};

const _: () = assert!(nnnoiseless::FRAME_SIZE == BLOCK_SIZE);

/// The swappable "Engine" setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineKind {
    /// No AI: lowest latency, raw mic.
    Off,
    /// RNNoise (nnnoiseless): tiny and fast, ~10 ms. Also the watchdog fallback.
    RnNoise,
    /// DeepFilterNet3 low-latency model (no lookahead). The default.
    DeepFilterLl,
    /// DeepFilterNet3 standard model (with lookahead): better, more delay.
    DeepFilter,
}

impl EngineKind {
    pub const ALL: [EngineKind; 4] = [Self::Off, Self::RnNoise, Self::DeepFilterLl, Self::DeepFilter];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::RnNoise => "rnnoise",
            Self::DeepFilterLl => "dfn3-ll",
            Self::DeepFilter => "dfn3",
        }
    }

    /// Delay the algorithm itself adds, from the models' published figures.
    pub fn algorithmic_latency_ms(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::RnNoise => 10.0,
            Self::DeepFilterLl => 20.0,
            Self::DeepFilter => 40.0,
        }
    }

    /// Model file this engine loads from the models folder, if any.
    pub fn model_file(self) -> Option<&'static str> {
        match self {
            Self::DeepFilterLl => Some("DeepFilterNet3_ll_onnx.tar.gz"),
            Self::DeepFilter => Some("DeepFilterNet3_onnx.tar.gz"),
            _ => None,
        }
    }

    pub(crate) fn index(self) -> u8 {
        Self::ALL.iter().position(|&k| k == self).unwrap_or(0) as u8
    }

    pub(crate) fn from_index(i: u8) -> Self {
        Self::ALL.get(i as usize).copied().unwrap_or(Self::Off)
    }
}

impl fmt::Display for EngineKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for EngineKind {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        Self::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(s)).ok_or_else(|| {
            let names: Vec<_> = Self::ALL.iter().map(|k| k.name()).collect();
            format!("unknown engine \"{s}\" (choose {})", names.join(", "))
        })
    }
}

pub trait Denoiser {
    fn process(&mut self, block: &mut [f32; BLOCK_SIZE]) -> Result<()>;
}

/// Build a denoiser. Runs on the AI thread (the DeepFilterNet model is not `Send`).
pub(crate) fn build(kind: EngineKind, models: &Path) -> Result<Box<dyn Denoiser>> {
    Ok(match kind {
        EngineKind::Off => Box::new(Bypass),
        EngineKind::RnNoise => Box::new(RnNoise::new()),
        EngineKind::DeepFilterLl | EngineKind::DeepFilter => {
            let file = models.join(kind.model_file().unwrap_or_default());
            Box::new(DeepFilter::load(&file)?)
        }
    })
}

struct Bypass;

impl Denoiser for Bypass {
    fn process(&mut self, _block: &mut [f32; BLOCK_SIZE]) -> Result<()> {
        Ok(())
    }
}

pub struct RnNoise {
    state: Box<DenoiseState<'static>>,
    input: [f32; BLOCK_SIZE],
}

impl RnNoise {
    pub fn new() -> Self {
        Self { state: DenoiseState::new(), input: [0.0; BLOCK_SIZE] }
    }
}

impl Default for RnNoise {
    fn default() -> Self {
        Self::new()
    }
}

impl Denoiser for RnNoise {
    fn process(&mut self, block: &mut [f32; BLOCK_SIZE]) -> Result<()> {
        // RNNoise works on 16-bit-range floats.
        for (i, s) in self.input.iter_mut().zip(block.iter()) {
            *i = s * 32768.0;
        }
        self.state.process_frame(block, &self.input);
        block.iter_mut().for_each(|s| *s *= 1.0 / 32768.0);
        Ok(())
    }
}

pub struct DeepFilter {
    model: DfTract,
    noisy: Array2<f32>,
    enhanced: Array2<f32>,
}

impl DeepFilter {
    pub fn load(file: &Path) -> Result<Self> {
        if !file.is_file() {
            return Err(format!("model not found: {} (pass --models <folder>)", file.display()).into());
        }
        let params = DfParams::new(file.to_path_buf())?;
        let model = DfTract::new(params, &RuntimeParams::default_with_ch(1))?;
        if model.sr != SAMPLE_RATE as usize || model.hop_size != BLOCK_SIZE {
            return Err(format!(
                "model runs at {} Hz / {} samples per hop; Cast needs {SAMPLE_RATE} / {BLOCK_SIZE}",
                model.sr, model.hop_size
            )
            .into());
        }
        Ok(Self { model, noisy: Array2::zeros((1, BLOCK_SIZE)), enhanced: Array2::zeros((1, BLOCK_SIZE)) })
    }
}

impl Denoiser for DeepFilter {
    fn process(&mut self, block: &mut [f32; BLOCK_SIZE]) -> Result<()> {
        self.noisy.iter_mut().zip(block.iter()).for_each(|(d, s)| *d = *s);
        self.model.process(self.noisy.view(), self.enhanced.view_mut())?;
        block.iter_mut().zip(self.enhanced.iter()).for_each(|(d, s)| *d = *s);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Deterministic white noise in [-amp, amp].
    fn noise(seed: &mut u32, amp: f32) -> [f32; BLOCK_SIZE] {
        let mut b = [0.0; BLOCK_SIZE];
        for s in b.iter_mut() {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 17;
            *seed ^= *seed << 5;
            *s = (*seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * amp;
        }
        b
    }

    fn energy(b: &[f32]) -> f32 {
        b.iter().map(|s| s * s).sum()
    }

    /// Feed 2 s of steady noise; the last second must come out much quieter.
    fn assert_suppresses_noise(d: &mut dyn Denoiser) -> f32 {
        let mut seed = 0x1234_5678;
        let (mut e_in, mut e_out) = (0.0, 0.0);
        let t = Instant::now();
        for i in 0..200 {
            let mut b = noise(&mut seed, 0.1);
            let before = energy(&b);
            d.process(&mut b).unwrap();
            assert!(b.iter().all(|s| s.is_finite()));
            if i >= 100 {
                e_in += before;
                e_out += energy(&b);
            }
        }
        let reduction_db = 10.0 * (e_in / e_out.max(1e-12)).log10();
        let rtf = t.elapsed().as_secs_f32() / 2.0;
        println!("noise reduction {reduction_db:.1} dB, real-time factor {rtf:.3}");
        assert!(reduction_db > 6.0, "only {reduction_db:.1} dB of noise removed");
        rtf
    }

    #[test]
    fn engine_names_round_trip() {
        for k in EngineKind::ALL {
            assert_eq!(k.name().parse::<EngineKind>().unwrap(), k);
            assert_eq!(EngineKind::from_index(k.index()), k);
        }
        assert!("nope".parse::<EngineKind>().is_err());
    }

    #[test]
    fn rnnoise_suppresses_white_noise() {
        assert_suppresses_noise(&mut RnNoise::new());
    }

    /// Runs when CAST_MODELS points at a folder with the DeepFilterNet models (CI downloads them).
    #[test]
    fn deepfilter_models_suppress_white_noise() {
        let Some(dir) = std::env::var_os("CAST_MODELS") else {
            println!("CAST_MODELS not set; skipping");
            return;
        };
        for kind in [EngineKind::DeepFilterLl, EngineKind::DeepFilter] {
            let mut d = build(kind, Path::new(&dir)).unwrap();
            println!("{kind}:");
            let rtf = assert_suppresses_noise(d.as_mut());
            assert!(rtf < 1.0, "{kind} is slower than real time (RTF {rtf:.2})");
        }
    }
}
