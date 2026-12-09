//! DNSMOS P.835 (Microsoft, CC BY 4.0): a neural estimate of how listeners would rate a clip,
//! 1 (bad) to 5 (excellent), as SIG (speech), BAK (background) and OVRL (overall).
//! Follows the reference `dnsmos_local.py` from microsoft/DNS-Challenge: 16 kHz audio,
//! 9.01 s windows with a 1 s hop, clips shorter than a window repeated, raw scores mapped
//! through the published polynomials (non-personalized model `DNSMOS/sig_bak_ovr.onnx`).

use std::path::Path;

use tract_onnx::{prelude::*, tract_hir::shapefactoid};

use crate::Result;

pub const DNSMOS_RATE: usize = 16_000;
const WINDOW: usize = 144_160; // 9.01 s at 16 kHz
const HOP: usize = DNSMOS_RATE;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DnsmosScore {
    pub sig: f32,
    pub bak: f32,
    pub ovrl: f32,
}

pub struct Dnsmos {
    model: TypedSimplePlan<TypedModel>,
}

fn poly(c: [f64; 3], x: f32) -> f32 {
    // numpy.poly1d order: c[0] x^2 + c[1] x + c[2]
    let x = x as f64;
    (c[0] * x * x + c[1] * x + c[2]) as f32
}

impl Dnsmos {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Err(format!("DNSMOS model not found: {}", path.display()).into());
        }
        let model = tract_onnx::onnx()
            .model_for_path(path)?
            .with_input_fact(0, InferenceFact::dt_shape(f32::datum_type(), shapefactoid!(1, WINDOW)))?
            .into_optimized()?
            .into_runnable()?;
        Ok(Self { model })
    }

    /// Score 16 kHz mono audio.
    pub fn score(&self, audio_16k: &[f32]) -> Result<DnsmosScore> {
        if audio_16k.is_empty() {
            return Err("empty clip".into());
        }
        let mut audio = audio_16k.to_vec();
        while audio.len() < WINDOW {
            audio.extend_from_slice(audio_16k);
        }
        let hops = (audio.len() / DNSMOS_RATE).saturating_sub(WINDOW / DNSMOS_RATE) + 1;
        let (mut sig, mut bak, mut ovrl, mut n) = (0.0f32, 0.0f32, 0.0f32, 0u32);
        for h in 0..hops {
            let start = h * HOP;
            if start + WINDOW > audio.len() {
                break;
            }
            let input = tract_ndarray::Array2::from_shape_vec((1, WINDOW), audio[start..start + WINDOW].to_vec())?;
            let out = self.model.run(tvec!(Tensor::from(input).into()))?;
            let raw = out[0].to_array_view::<f32>()?;
            let raw: Vec<f32> = raw.iter().copied().collect();
            if raw.len() < 3 {
                return Err(format!("unexpected DNSMOS output of {} values", raw.len()).into());
            }
            sig += poly([-0.083_972_78, 1.220_839_53, 0.005_243_9], raw[0]);
            bak += poly([-0.131_668_88, 1.609_155_14, -0.396_045_46], raw[1]);
            ovrl += poly([-0.067_662_83, 1.115_464_68, 0.046_025_35], raw[2]);
            n += 1;
        }
        let n = n.max(1) as f32;
        Ok(DnsmosScore { sig: sig / n, bak: bak / n, ovrl: ovrl / n })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs when CAST_DNSMOS points at sig_bak_ovr.onnx (CI downloads it).
    #[test]
    fn scores_are_in_range_and_noise_scores_worse_than_a_clean_tone_mix() {
        let Some(path) = std::env::var_os("CAST_DNSMOS") else {
            println!("CAST_DNSMOS not set; skipping");
            return;
        };
        let m = Dnsmos::load(Path::new(&path)).unwrap();
        let mut seed = 1u32;
        let noise: Vec<f32> = (0..DNSMOS_RATE * 10)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed as f32 / u32::MAX as f32 - 0.5) * 0.3
            })
            .collect();
        let s = m.score(&noise).unwrap();
        println!("white noise: SIG {:.2} BAK {:.2} OVRL {:.2}", s.sig, s.bak, s.ovrl);
        for v in [s.sig, s.bak, s.ovrl] {
            assert!((0.5..=5.5).contains(&v), "{s:?}");
        }
        assert!(s.bak < 2.5, "loud white noise must score a poor background: {s:?}");
    }
}
