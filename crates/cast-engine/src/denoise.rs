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
    /// DeepFilterNet3 low-latency model (no lookahead). The default: 20 ms less delay than `DeepFilter`, and
    /// it keeps more of the voice and removes typing far better, for ~3-4x the CPU.
    DeepFilterLl,
    /// DeepFilterNet3 standard model (with lookahead): for PCs with less to spare.
    DeepFilter,
    /// DPDFNet-2, 48 kHz (Ceva, Apache-2.0): DeepFilterNet2 + 2 dual-path RNN blocks. Candidate;
    /// ~25x the CPU of `DeepFilter` under tract. (DPDFNet-8 ran at 1.9x real time: not offered.)
    DpdfNet2,
}

impl EngineKind {
    pub const DEFAULT: EngineKind = Self::DeepFilterLl;

    pub const ALL: [EngineKind; 5] =
        [Self::Off, Self::RnNoise, Self::DeepFilterLl, Self::DeepFilter, Self::DpdfNet2];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::RnNoise => "rnnoise",
            Self::DeepFilterLl => "dfn3-ll",
            Self::DeepFilter => "dfn3",
            Self::DpdfNet2 => "dpdfnet2",
        }
    }

    /// Delay the model adds, measured with `cast bench` (cross-correlation, 2026-12-09).
    /// The published figures (20 / 40 ms for the DeepFilterNet models) are 10 ms high.
    pub fn algorithmic_latency_ms(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::RnNoise => 10.0,
            Self::DeepFilterLl => 10.0,
            Self::DeepFilter => 30.0,
            Self::DpdfNet2 => crate::dpdfnet::DELAY_SAMPLES as f32 * 1000.0 / SAMPLE_RATE as f32,
        }
    }

    /// Model file this engine loads from the models folder, if any.
    pub fn model_file(self) -> Option<&'static str> {
        match self {
            Self::DeepFilterLl => Some("DeepFilterNet3_ll_onnx.tar.gz"),
            Self::DeepFilter => Some("DeepFilterNet3_onnx.tar.gz"),
            Self::DpdfNet2 => Some("dpdfnet2_48khz_hr.onnx"),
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
    /// Most the model may turn noise down, in dB (100 = no limit).
    fn set_max_reduction(&mut self, _db: f32) {}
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
        EngineKind::DpdfNet2 => {
            let file = models.join(kind.model_file().unwrap_or_default());
            Box::new(crate::dpdfnet::DpdfNet::load(&file)?)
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
    /// Share of the original kept, which caps how far noise is turned down.
    floor: f32,
}

impl RnNoise {
    pub fn new() -> Self {
        Self { state: DenoiseState::new(), input: [0.0; BLOCK_SIZE], floor: 0.0 }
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
        let floor = self.floor;
        for (s, dry) in block.iter_mut().zip(self.input.iter()) {
            // Mix some of the original back in: pure noise ends up exactly `floor` down.
            *s = (*s + floor * (dry - *s)) * (1.0 / 32768.0);
        }
        Ok(())
    }

    fn set_max_reduction(&mut self, db: f32) {
        self.floor = if db >= 100.0 { 0.0 } else { 10f32.powf(-db.max(0.0) / 20.0) };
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
        // Below this local SNR the model mutes the moment altogether. Its own default, -10 dB, muted quiet
        // word endings in a room with an air conditioner and typing (measured 2026-12-28 on real room noise:
        // 70% of them lost at -10, 26% at -15; with the low-latency model 36% and 10%).
        const MUTE_BELOW_DB: f32 = -15.0;
        let runtime = RuntimeParams::default_with_ch(1).with_thresholds(MUTE_BELOW_DB, 30.0, 20.0);
        let model = DfTract::new(params, &runtime)?;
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

    fn set_max_reduction(&mut self, db: f32) {
        self.model.set_atten_lim(db.clamp(0.0, 100.0));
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

    /// Feed 2 s of steady noise (white, or low-passed like a fan when `smooth`).
    /// Returns (dB removed over the last second, real-time factor).
    fn noise_reduction(d: &mut dyn Denoiser, amp: f32, smooth: bool) -> (f32, f32) {
        let mut seed = 0x1234_5678;
        let mut lp = 0.0f32;
        let (mut e_in, mut e_out) = (0.0, 0.0);
        let t = Instant::now();
        for i in 0..200 {
            let mut b = noise(&mut seed, amp);
            if smooth {
                for s in b.iter_mut() {
                    lp += 0.1 * (*s - lp);
                    *s = lp * 3.0;
                }
            }
            let before = energy(&b);
            d.process(&mut b).unwrap();
            assert!(b.iter().all(|s| s.is_finite()));
            if i >= 100 {
                e_in += before;
                e_out += energy(&b);
            }
        }
        let reduction_db = 10.0 * (e_in / e_out.max(1e-12)).log10();
        (reduction_db, t.elapsed().as_secs_f32() / 2.0)
    }

    /// Best reduction over quiet-to-loud white and fan-like noise; prints each case.
    fn best_reduction(make: impl Fn() -> Box<dyn Denoiser>) -> (f32, f32) {
        let (mut best, mut worst_rtf) = (f32::MIN, 0.0f32);
        for smooth in [false, true] {
            for amp in [0.003, 0.01, 0.03, 0.1] {
                let (db, rtf) = noise_reduction(make().as_mut(), amp, smooth);
                let kind = if smooth { "fan" } else { "white" };
                println!("  {kind:>5} noise at {:>6.1} dBFS peak: {db:>6.1} dB removed, RTF {rtf:.3}", to_db(amp));
                best = best.max(db);
                worst_rtf = worst_rtf.max(rtf);
            }
        }
        (best, worst_rtf)
    }

    fn to_db(x: f32) -> f32 {
        20.0 * x.log10()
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
    fn rnnoise_suppresses_steady_noise() {
        println!("rnnoise:");
        let (best, rtf) = best_reduction(|| Box::new(RnNoise::new()));
        assert!(best > 3.0, "rnnoise removed at most {best:.1} dB of steady noise");
        assert!(rtf < 1.0);
    }

    /// Runs when CAST_MODELS points at a folder with the DeepFilterNet models (CI downloads them).
    #[test]
    fn deepfilter_models_suppress_white_noise() {
        let Some(dir) = std::env::var_os("CAST_MODELS") else {
            println!("CAST_MODELS not set; skipping");
            return;
        };
        for kind in [EngineKind::DeepFilterLl, EngineKind::DeepFilter, EngineKind::DpdfNet2] {
            println!("{kind}:");
            let (best, rtf) = best_reduction(|| build(kind, Path::new(&dir)).unwrap());
            assert!(best > 6.0, "{kind} removed at most {best:.1} dB of steady noise");
            assert!(rtf < 1.0, "{kind} is slower than real time (RTF {rtf:.2})");
        }
    }
}
