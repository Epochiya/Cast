//! Offline rendering: the live pipeline (pre-chain -> AI -> post-chain) run block by block on a
//! buffer, with no devices and no threads. Same code as live, so what the benchmark measures is
//! what you hear.

use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::bypass::Tail;
use crate::denoise::{self, Denoiser};
use crate::dsp::chain::{self, PostChain, PreChain, CHAIN_LATENCY_MS};
use crate::idle::{FloorTracker, IdleGate};
use crate::voices::{self, VoiceFilter};
use crate::{ChainParams, EngineKind, Processor, Result, Stats, BLOCK_SIZE, SAMPLE_RATE};

pub struct Renderer {
    engine: EngineKind,
    pre: PreChain,
    denoiser: Option<Box<dyn Denoiser>>,
    voices: Option<VoiceFilter>,
    post: PostChain,
    /// Smart idle, as on the live AI thread.
    gate: IdleGate,
    idle_on: bool,
    reduction_db: f32,
    idle_blocks: u64,
    model_calls: u64,
    room: FloorTracker,
    tail: Tail,
    pub stats: Arc<Stats>,
    ai_time: Duration,
    chain_time: Duration,
    blocks: u64,
}

impl Renderer {
    pub fn new(engine: EngineKind, models: &Path, params: &ChainParams) -> Result<Self> {
        let stats = Arc::new(Stats::default());
        let (pre, post, _control) = chain::build(params, stats.clone());
        let reduction = params.effective().denoise.max_reduction_db;
        let denoiser = if engine == EngineKind::Off {
            None
        } else {
            let mut d = denoise::build(engine, models)?;
            d.set_max_reduction(reduction);
            Some(d)
        };
        // Runs even with the engine off (Hush is a denoiser too), as live.
        let voices = if params.voices.enabled {
            let mut v = voices::load(models)?;
            v.set_max_reduction(reduction);
            Some(v)
        } else {
            None
        };
        let mut gate = IdleGate::new(engine.algorithmic_latency_ms());
        gate.set_after_ms(params.idle.after_ms);
        Ok(Self {
            engine,
            pre,
            denoiser,
            voices,
            post,
            gate,
            idle_on: params.idle.enabled,
            reduction_db: reduction,
            idle_blocks: 0,
            model_calls: 0,
            room: FloorTracker::new(),
            tail: Tail::new(),
            stats,
            ai_time: Duration::ZERO,
            chain_time: Duration::ZERO,
            blocks: 0,
        })
    }

    /// As `Engine::set_bypass`: from the next block, the raw mic (or the processing again).
    pub fn set_bypass(&self, on: bool) {
        self.stats.bypassed.store(on, Relaxed);
    }

    /// Process 48 kHz mono audio. The output has the same length and carries the same delay
    /// as live (model + chain lookahead), without the device and queue delays.
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity(input.len() + BLOCK_SIZE);
        for chunk in input.chunks(BLOCK_SIZE) {
            let mut block = [0.0f32; BLOCK_SIZE];
            block[..chunk.len()].copy_from_slice(chunk);

            let mic = block;
            let quiet = self.room.update(&mic).quiet;
            let t = Instant::now();
            self.pre.process(&mut block);
            let mut chain = t.elapsed();
            let t = Instant::now();
            if self.denoiser.is_some() || self.voices.is_some() {
                let (denoiser, voices) = (&mut self.denoiser, &mut self.voices);
                let step = self.gate.process(&mut block, self.idle_on, self.reduction_db, |b| {
                    if let Some(d) = denoiser.as_mut() {
                        let raw = *b;
                        if d.process(b).is_err() {
                            *b = raw;
                        }
                    }
                    if let Some(v) = voices.as_mut() {
                        let _ = v.process(b);
                    }
                });
                self.idle_blocks += step.idle as u64;
                self.model_calls += step.model_calls as u64;
            }
            self.ai_time += t.elapsed();
            let t = Instant::now();
            self.post.process(&mut block);
            chain += t.elapsed();
            self.chain_time += chain;
            let delay = (self.nominal_latency_ms() * SAMPLE_RATE as f32 / 1000.0).round() as usize;
            self.tail.process(&mut block, &mic, quiet, delay, &self.stats);
            self.blocks += 1;
            out.extend_from_slice(&block);
        }
        out.truncate(input.len());
        out
    }

    /// Model time as a share of real time (1.0 = just keeping up on one core).
    pub fn ai_real_time_factor(&self) -> f64 {
        self.ai_time.as_secs_f64() / self.audio_seconds().max(1e-9)
    }

    /// Share of blocks the model was skipped for (smart idle), 0..1.
    pub fn idle_share(&self) -> f64 {
        self.idle_blocks as f64 / self.blocks.max(1) as f64
    }

    /// Model calls per block (1.0 without smart idle; pre-roll on waking counts too).
    pub fn model_calls_per_block(&self) -> f64 {
        self.model_calls as f64 / self.blocks.max(1) as f64
    }

    /// Chain (everything except the model) as a share of real time.
    pub fn chain_real_time_factor(&self) -> f64 {
        self.chain_time.as_secs_f64() / self.audio_seconds().max(1e-9)
    }

    fn audio_seconds(&self) -> f64 {
        self.blocks as f64 * BLOCK_SIZE as f64 / SAMPLE_RATE as f64
    }

    /// The delay this pipeline is expected to add (measured model figure + voice stage + chain
    /// lookahead).
    pub fn nominal_latency_ms(&self) -> f32 {
        let voices = self.voices.as_ref().map_or(0.0, |v| v.latency_ms());
        self.engine.algorithmic_latency_ms() + voices + CHAIN_LATENCY_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    #[test]
    fn off_engine_and_off_preset_is_a_pure_chain_delay() {
        let params = ChainParams::preset("off").unwrap();
        let mut r = Renderer::new(EngineKind::Off, Path::new("."), &params).unwrap();
        let input: Vec<f32> = (0..4800).map(|i| 0.3 * (2.0 * PI * 440.0 * i as f32 / 48_000.0).sin()).collect();
        let out = r.process(&input);
        assert_eq!(out.len(), input.len());
        let d = crate::dsp::chain::CHAIN_LATENCY_MS * 48.0;
        let d = d.round() as usize;
        for i in d..out.len() {
            assert!((out[i] - input[i - d]).abs() < 1e-5);
        }
    }

    #[test]
    fn rnnoise_renders_with_timing() {
        let mut r = Renderer::new(EngineKind::RnNoise, Path::new("."), &ChainParams::default()).unwrap();
        let input = vec![0.01f32; 48_000];
        let out = r.process(&input);
        assert_eq!(out.len(), 48_000);
        assert!(out.iter().all(|s| s.is_finite()));
        assert!(r.ai_real_time_factor() > 0.0 && r.ai_real_time_factor() < 1.0);
        assert!(r.nominal_latency_ms() > 10.0);
    }

    #[test]
    fn voices_need_their_model_and_add_their_delay() {
        let mut params = ChainParams::preset("off").unwrap();
        params.voices.enabled = true;
        assert!(Renderer::new(EngineKind::Off, Path::new("no-such-folder"), &params).is_err());
        assert!(Renderer::new(EngineKind::RnNoise, Path::new("no-such-folder"), &params).is_err());

        let Some(dir) = std::env::var_os("CAST_MODELS") else {
            println!("CAST_MODELS not set; skipping the model part");
            return;
        };
        let mut r = Renderer::new(EngineKind::RnNoise, Path::new(&dir), &params).unwrap();
        assert!((r.nominal_latency_ms() - (10.0 + 13.0 + CHAIN_LATENCY_MS)).abs() < 1e-3);
        let input: Vec<f32> = (0..96_000).map(|i| 0.3 * (2.0 * PI * 1000.0 * i as f32 / 48_000.0).sin()).collect();
        let out = r.process(&input);
        assert!(out.iter().all(|s| s.is_finite()));
        assert!(r.ai_real_time_factor() < 1.0);
        // Engine off: the voice stage alone.
        let r = Renderer::new(EngineKind::Off, Path::new(&dir), &params).unwrap();
        assert!((r.nominal_latency_ms() - (13.0 + CHAIN_LATENCY_MS)).abs() < 1e-3);
    }

    /// Render `input`, flipping the bypass every `every` blocks (0 = never).
    fn render(params: &ChainParams, engine: EngineKind, input: &[f32], every: usize) -> (Vec<f32>, Renderer) {
        let mut r = Renderer::new(engine, Path::new("."), params).unwrap();
        let mut out = Vec::new();
        for (n, chunk) in input.chunks(BLOCK_SIZE).enumerate() {
            if every > 0 && n % every == 0 {
                r.set_bypass((n / every) % 2 == 1);
            }
            out.extend(r.process(chunk));
        }
        (out, r)
    }

    #[test]
    fn bypass_lines_up_with_the_processed_path() {
        // A chain that only delays: flipping the bypass must change nothing at all.
        let mut seed = 51;
        let input = crate::idle::tests::speech(&mut seed, -20.0, -60.0, 2.0);
        let params = ChainParams::preset("off").unwrap();
        let (steady, _) = render(&params, EngineKind::Off, &input, 0);
        let (flipped, _) = render(&params, EngineKind::Off, &input, 7);
        let worst = steady.iter().zip(&flipped).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        println!("bypass, delay-only chain: largest difference {worst:e}");
        assert!(worst < 1e-5, "{worst}");
    }

    #[test]
    fn bypass_does_not_click() {
        let mut seed = 52;
        let input = crate::idle::tests::speech(&mut seed, -20.0, -45.0, 6.0);
        let params = ChainParams { input_gain_db: 6.0, ..ChainParams::default() };
        let (cast, r) = render(&params, EngineKind::RnNoise, &input, 0);
        let (flipped, _) = render(&params, EngineKind::RnNoise, &input, 23);
        let delay = (r.nominal_latency_ms() * 48.0).round() as usize;
        let mic: Vec<f32> = std::iter::repeat_n(0.0, delay).chain(input.iter().copied()).take(input.len()).collect();

        // No click: every step between samples is one the mic or Cast's own output makes there, plus
        // at most the crossfade's share (1/480 of the gap between the two).
        let (mut heard_mic, mut heard_cast, mut worst) = (0, 0, f32::MIN);
        for i in 1..cast.len() {
            let own = (cast[i] - cast[i - 1]).abs().max((mic[i] - mic[i - 1]).abs());
            let gap = (cast[i] - mic[i]).abs().max((cast[i - 1] - mic[i - 1]).abs());
            let extra = (flipped[i] - flipped[i - 1]).abs() - own;
            worst = worst.max(extra);
            assert!(extra <= gap / BLOCK_SIZE as f32 + 1e-5, "step at sample {i}: {extra}");
            heard_mic += (flipped[i] == mic[i]) as usize;
            heard_cast += (flipped[i] == cast[i]) as usize;
        }
        println!("bypass, {} flips: largest step beyond the signal's own {worst:.5}", cast.len() / BLOCK_SIZE / 23);
        assert!(heard_mic > cast.len() / 3 && heard_cast > cast.len() / 3, "{heard_mic} {heard_cast}");
    }

    #[test]
    fn noise_levels_leave_out_casts_own_gain() {
        let mut seed = 53;
        let input = crate::idle::tests::noise(&mut seed, -50.0, 4 * 48_000);
        // Louder on purpose, nothing removed: the two levels must agree.
        let mut params = ChainParams { input_gain_db: 12.0, ..ChainParams::preset("off").unwrap() };
        params.compressor.enabled = true;
        params.compressor.threshold_db = 0.0;
        params.compressor.makeup_db = 6.0;
        let (_, r) = render(&params, EngineKind::Off, &input, 0);
        let s = r.stats.snapshot();
        let (before, after) = (s.noise_in_db.unwrap(), s.noise_out_db.unwrap());
        println!("noise, +18 dB of gain only: {before:.1} -> {after:.1} dBFS");
        assert!((before + 50.0).abs() < 1.0 && (after - before).abs() < 0.5, "{before} {after}");

        // With noise removal on, the output is far quieter, bypassed or not.
        for every in [0, 100] {
            let (_, r) = render(&ChainParams::default(), EngineKind::RnNoise, &input, every);
            let s = r.stats.snapshot();
            let cut = s.noise_in_db.unwrap() - s.noise_out_db.unwrap();
            println!("noise, rnnoise + podcast: {cut:.1} dB less");
            assert!(cut > 15.0, "{cut}");
        }
    }
}
