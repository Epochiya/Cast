//! Other-voices suppression (step 6), with Hush: a DeepFilterNet3 fine-tuned at 16 kHz to also
//! turn down people talking in the background (https://github.com/pulp-vision/Hush, Apache-2.0).
//! Runs on the AI thread after the denoiser.
//!
//! Hush only sees 0-8 kHz, and Cast is full band. Sending the voice through 16 kHz and back
//! would throw away everything above 8 kHz, so the block is split instead:
//!   low band  (0-7.2 kHz): down to 16 kHz -> Hush -> back up to 48 kHz;
//!   high band (the rest):  the input minus its own 16 kHz round trip, delayed to line up, and
//!                          scaled by how much Hush turned the low band down in that block.
//! With a model that changes nothing, the two bands add back up to the input exactly (delayed).
//!
//! Delay: 3 ms for the round trip + the model's 10 ms = 13 ms, all counted in the latency figures.

use std::path::Path;

use df::tract::{DfParams, DfTract, ReduceMask, RuntimeParams};
use ndarray::Array2;

use crate::resample::{DelayLine, Downsampler, Upsampler, BLOCK_16K, RATIO, ROUND_TRIP_48K};
use crate::{Result, BLOCK_SIZE, SAMPLE_RATE};

/// Model file in the models folder.
pub const MODEL_FILE: &str = "hush_16k_onnx.tar.gz";

/// A 16 kHz model that works on 10 ms blocks.
pub(crate) trait Model16k {
    fn process(&mut self, x: &[f32; BLOCK_16K], y: &mut [f32; BLOCK_16K]) -> Result<()>;
    /// Delay the model adds, in 16 kHz samples.
    fn delay(&self) -> usize;
    fn set_max_reduction(&mut self, _db: f32) {}
}

pub(crate) struct Hush {
    model: DfTract,
    x: Array2<f32>,
    y: Array2<f32>,
}

impl Hush {
    fn load(file: &Path) -> Result<Self> {
        if !file.is_file() {
            return Err(format!("voice model not found: {} (run models/fetch.ps1)", file.display()).into());
        }
        // The settings Hush's own runtime uses (weya_nc): frames are zeroed below -15 dB local
        // SNR (the deep_filter default, -10, cut real speech) and both stages run up to 35 dB.
        let runtime = RuntimeParams::new(1, 0.0, 100.0, -15.0, 35.0, 35.0, ReduceMask::MAX);
        let model = DfTract::new(DfParams::new(file.to_path_buf())?, &runtime)?;
        if model.sr != SAMPLE_RATE as usize / RATIO || model.hop_size != BLOCK_16K {
            return Err(format!(
                "voice model runs at {} Hz / {} samples per hop; Cast needs 16000 / {BLOCK_16K}",
                model.sr, model.hop_size
            )
            .into());
        }
        Ok(Self { model, x: Array2::zeros((1, BLOCK_16K)), y: Array2::zeros((1, BLOCK_16K)) })
    }
}

impl Model16k for Hush {
    fn process(&mut self, x: &[f32; BLOCK_16K], y: &mut [f32; BLOCK_16K]) -> Result<()> {
        self.x.iter_mut().zip(x.iter()).for_each(|(d, s)| *d = *s);
        self.model.process(self.x.view(), self.y.view_mut())?;
        y.iter_mut().zip(self.y.iter()).for_each(|(d, s)| *d = *s);
        Ok(())
    }

    /// The STFT overlap plus any lookahead frames (the same rule gives DeepFilterNet3's measured
    /// 30 ms at 48 kHz). Hush has no lookahead: 160 samples, 10 ms.
    fn delay(&self) -> usize {
        self.model.fft_size - self.model.hop_size + self.model.lookahead * self.model.hop_size
    }

    fn set_max_reduction(&mut self, db: f32) {
        self.model.set_atten_lim(db.clamp(0.0, 100.0));
    }
}

/// The full-band stage around a 16 kHz model.
pub(crate) struct VoiceFilter<M: Model16k = Hush> {
    model: M,
    down: Downsampler,
    up_wet: Upsampler,
    up_dry: Upsampler,
    x16: [f32; BLOCK_16K],
    y16: [f32; BLOCK_16K],
    dry16: [f32; BLOCK_16K],
    wet: [f32; BLOCK_SIZE],
    lo: [f32; BLOCK_SIZE],
    /// 16 kHz input, delayed to line up with the model's output (for the gain).
    dry16_delay: DelayLine,
    /// 48 kHz input, delayed to line up with its own round trip.
    dry48_delay: DelayLine,
    /// High band, delayed by the model's delay.
    high_delay: DelayLine,
    /// High-band gain at the end of the last block.
    gain: f32,
    /// Slow energy sums of the model's input and output, and the make-up gain they give.
    energy_in: f32,
    energy_out: f32,
    makeup: f32,
}

/// Per-block memory of the make-up gain's energy sums (~2 s).
const LEVEL_KEEP: f32 = 0.995;
/// Most make-up gain: +12 dB.
const MAX_MAKEUP: f32 = 4.0;

/// Load Hush from the models folder.
pub(crate) fn load(models: &Path) -> Result<VoiceFilter<Hush>> {
    Ok(VoiceFilter::new(Hush::load(&models.join(MODEL_FILE))?))
}

impl<M: Model16k> VoiceFilter<M> {
    pub(crate) fn new(model: M) -> Self {
        let d16 = model.delay();
        Self {
            model,
            down: Downsampler::new(),
            up_wet: Upsampler::new(),
            up_dry: Upsampler::new(),
            x16: [0.0; BLOCK_16K],
            y16: [0.0; BLOCK_16K],
            dry16: [0.0; BLOCK_16K],
            wet: [0.0; BLOCK_SIZE],
            lo: [0.0; BLOCK_SIZE],
            dry16_delay: DelayLine::new(d16),
            dry48_delay: DelayLine::new(ROUND_TRIP_48K),
            high_delay: DelayLine::new(d16 * RATIO),
            gain: 1.0,
            energy_in: 0.0,
            energy_out: 0.0,
            makeup: 1.0,
        }
    }

    /// Delay this stage adds, in 48 kHz samples.
    pub(crate) fn delay_samples(&self) -> usize {
        ROUND_TRIP_48K + self.model.delay() * RATIO
    }

    pub(crate) fn latency_ms(&self) -> f32 {
        self.delay_samples() as f32 * 1000.0 / SAMPLE_RATE as f32
    }

    pub(crate) fn set_max_reduction(&mut self, db: f32) {
        self.model.set_max_reduction(db);
    }

    /// Process one block in place. On a model error the low band passes through unchanged (the
    /// block stays valid and in time) and the error is returned to be counted.
    pub(crate) fn process(&mut self, block: &mut [f32; BLOCK_SIZE]) -> Result<()> {
        self.down.process(block, &mut self.x16);
        let result = self.model.process(&self.x16, &mut self.y16);
        for (d, x) in self.dry16.iter_mut().zip(self.x16.iter()) {
            *d = self.dry16_delay.push(*x);
        }
        if result.is_err() {
            self.y16 = self.dry16;
        }

        // Hush also changes the level of the voice it keeps (its own reference outputs are
        // 4-14 dB below their inputs). Undo its long-term gain, energy-weighted so the loudest
        // voice (yours) sets it, so only what it turns down *more* than that (other voices,
        // noise) ends up quieter.
        let e_in: f32 = self.dry16.iter().map(|s| s * s).sum();
        let e_out: f32 = self.y16.iter().map(|s| s * s).sum();
        self.energy_in = LEVEL_KEEP * self.energy_in + e_in;
        self.energy_out = LEVEL_KEEP * self.energy_out + e_out;
        let makeup_start = self.makeup;
        if self.energy_in > 1e-9 && self.energy_out > 1e-12 {
            self.makeup = (self.energy_in / self.energy_out).sqrt().clamp(1.0, MAX_MAKEUP);
        }

        // How far the model turned this block down, after make-up; the high band follows.
        // Down at once, back up over a couple of blocks, and held through silence.
        let start = self.gain;
        if e_in > 1e-9 {
            let target = ((e_out / e_in).sqrt() * self.makeup).min(1.0);
            self.gain = if target < start { target } else { start + 0.5 * (target - start) };
        }

        self.up_wet.process(&self.y16, &mut self.wet);
        self.up_dry.process(&self.x16, &mut self.lo);
        let step = (self.gain - start) / BLOCK_SIZE as f32;
        let makeup_step = (self.makeup - makeup_start) / BLOCK_SIZE as f32;
        for (n, s) in block.iter_mut().enumerate() {
            let high = self.dry48_delay.push(*s) - self.lo[n];
            let high = self.high_delay.push(high);
            let i = (n + 1) as f32;
            *s = (makeup_start + makeup_step * i) * self.wet[n] + (start + step * i) * high;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Stand-in model: passes audio through after `delay` samples, times `gain`; blocks
    /// quieter than `quiet.0` RMS (a "background voice") get `quiet.1` on top.
    struct Fake {
        line: DelayLine,
        delay: usize,
        gain: f32,
        quiet: (f32, f32),
    }

    impl Fake {
        fn new(delay: usize, gain: f32) -> Self {
            Self { line: DelayLine::new(delay), delay, gain, quiet: (0.0, 1.0) }
        }
    }

    impl Model16k for Fake {
        fn process(&mut self, x: &[f32; BLOCK_16K], y: &mut [f32; BLOCK_16K]) -> Result<()> {
            for (o, i) in y.iter_mut().zip(x) {
                *o = self.line.push(*i);
            }
            let rms = (y.iter().map(|s| s * s).sum::<f32>() / BLOCK_16K as f32).sqrt();
            let g = if rms < self.quiet.0 { self.gain * self.quiet.1 } else { self.gain };
            y.iter_mut().for_each(|s| *s *= g);
            Ok(())
        }
        fn delay(&self) -> usize {
            self.delay
        }
    }

    /// Full-band test signal: tones across the whole range plus noise.
    fn signal(n: usize) -> Vec<f32> {
        let mut seed = 0x9e37_79b9u32;
        (0..n)
            .map(|i| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let t = i as f32 / 48_000.0;
                let tones: f32 = [150.0, 1000.0, 4000.0, 7500.0, 11_000.0, 16_000.0]
                    .iter()
                    .map(|f| 0.05 * (std::f32::consts::TAU * f * t).sin())
                    .sum();
                tones + (seed as f32 / u32::MAX as f32 - 0.5) * 0.05
            })
            .collect()
    }

    fn run<M: Model16k>(f: &mut VoiceFilter<M>, x: &[f32]) -> Vec<f32> {
        let mut out = Vec::new();
        for c in x.as_chunks::<BLOCK_SIZE>().0 {
            let mut b = *c;
            f.process(&mut b).unwrap();
            out.extend_from_slice(&b);
        }
        out
    }

    #[test]
    fn transparent_model_gives_back_the_full_band_input_delayed() {
        let mut f = VoiceFilter::new(Fake::new(160, 1.0));
        assert_eq!(f.delay_samples(), 144 + 480);
        assert!((f.latency_ms() - 13.0).abs() < 1e-4);
        let x = signal(48_000);
        let y = run(&mut f, &x);
        let d = f.delay_samples();
        let err = y[d..].iter().zip(&x).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 1e-4, "max error {err}");
    }

    #[test]
    fn muting_model_mutes_the_high_band_too() {
        let mut f = VoiceFilter::new(Fake::new(160, 0.0));
        let x = signal(48_000);
        let y = run(&mut f, &x);
        let tail = &y[4800..];
        let peak = tail.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak < 1e-3, "left over: {peak}");
    }

    #[test]
    fn a_steady_level_change_is_made_up() {
        // Hush-like: everything 6 dB down. The voice must come out at its own level.
        let mut f = VoiceFilter::new(Fake::new(160, 0.5));
        let x = signal(48_000);
        let y = run(&mut f, &x);
        let d = f.delay_samples();
        let err = y[d + 4800..].iter().zip(&x[4800..]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 1e-3, "max error {err}");
    }

    #[test]
    fn what_the_model_turns_down_more_stays_down_full_band() {
        // Half-second turns: a loud voice, then a quiet "background" one that the model cuts
        // by a further 20 dB on top of its general 6 dB.
        let mut f = VoiceFilter::new(Fake { quiet: (0.03, 0.1), ..Fake::new(160, 0.5) });
        let x: Vec<f32> = signal(48_000 * 4)
            .into_iter()
            .enumerate()
            .map(|(i, s)| if (i / 24_000) % 2 == 0 { s } else { 0.1 * s })
            .collect();
        let y = run(&mut f, &x);
        let d = f.delay_samples();
        let e = |v: &[f32]| v.iter().map(|s| s * s).sum::<f32>();
        for seg in 4..8 {
            // Skip 50 ms each side of the switch.
            let (a, b) = (seg * 24_000 + 2400, (seg + 1) * 24_000 - 2400);
            let db = 10.0 * (e(&y[a + d..b + d]) / e(&x[a..b])).log10();
            if seg % 2 == 0 {
                assert!(db.abs() < 1.0, "loud voice changed by {db:.1} dB");
            } else {
                assert!(db < -15.0, "background voice only {db:.1} dB down");
            }
        }
        // The high band (above 8.5 kHz) follows: check the 11 and 16 kHz tones are cut too.
        let hp = |v: &[f32]| -> Vec<f32> { v.windows(2).map(|w| w[1] - w[0]).collect() };
        let (a, b) = (5 * 24_000 + 2400, 6 * 24_000 - 2400);
        let db = 10.0 * (e(&hp(&y[a + d..b + d])) / e(&hp(&x[a..b]))).log10();
        assert!(db < -15.0, "background high band only {db:.1} dB down");
    }

    /// Runs when CAST_MODELS points at the models folder (CI downloads them).
    #[test]
    fn hush_loads_and_runs_in_real_time() {
        let Some(dir) = std::env::var_os("CAST_MODELS") else {
            println!("CAST_MODELS not set; skipping");
            return;
        };
        let mut f = load(Path::new(&dir)).unwrap();
        assert_eq!(f.delay_samples(), 144 + 480, "Hush should add 10 ms + the 3 ms round trip");
        // Steady white noise: Hush is a DeepFilterNet3 underneath, so it removes it.
        let mut seed = 0x1234_5678u32;
        let x: Vec<f32> = (0..96_000)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * 0.03
            })
            .collect();
        let t = Instant::now();
        let y = run(&mut f, &x);
        let rtf = t.elapsed().as_secs_f32() / 2.0;
        assert!(y.iter().all(|s| s.is_finite()));
        let e = |v: &[f32]| v.iter().map(|s| s * s).sum::<f32>();
        let removed = 10.0 * (e(&x[48_000..]) / e(&y[48_000..]).max(1e-12)).log10();
        println!("hush: white noise: {removed:.1} dB removed, RTF {rtf:.3}");
        assert!(removed > 6.0, "Hush removed only {removed:.1} dB of steady noise");
        assert!(rtf < 1.0, "Hush is slower than real time (RTF {rtf:.2})");
    }
}
