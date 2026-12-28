//! Smart idle (SPEC §2) and the room-noise tracker behind auto-adapt (SPEC §6).
//!
//! - [`Vad`]: a cheap voice activity detector (block energy against a tracked noise floor, with
//!   hangover). O(block), no allocation: safe on the audio threads.
//! - [`IdleGate`]: wraps the AI model on the AI thread. After [`IDLE_AFTER_MS`] of no speech it stops
//!   calling the model and outputs the raw signal turned down by the denoiser's maximum reduction
//!   (what the model produces for pure background anyway), delayed like the model's output, so the
//!   chain after it (expander, limiter, meters) runs as normal. On speech it wakes up at once and first
//!   feeds the model the blocks it skipped just before (pre-roll), so the model's lookahead and
//!   recurrent state are current and the first syllable comes out processed, then crossfades over
//!   one block. Entering idle crossfades the same way: no clicks.
//!   A slow model (DPDFNet-2 takes ~3 ms per block) spreads the pre-roll over a few blocks instead of
//!   missing the output's deadline; the delayed mic is heard meanwhile.
//! - [`FloorTracker`]: on the input thread, a slow estimate of the room's noise floor during
//!   non-speech, compared with the floor the active preset's Mic Scan measured. 10 dB away for 20 s
//!   raises "environment changed"; it clears once back within 6 dB for 5 s.
//!
//! Why 1.5 s: pauses inside and between sentences are mostly under a second, so 1.5 s keeps the
//! model running through normal talking and idles while you listen (most of a call). Waking costs a
//! burst of pre-roll model calls, so going idle at every short pause would spend more than it saves.

use std::time::Instant;

use crate::BLOCK_SIZE;

/// Silence before the model is skipped.
pub const IDLE_AFTER_MS: f32 = 1500.0;
/// A block is voice when its energy is this far above the tracked floor.
const VAD_THRESHOLD_DB: f32 = 9.0;
/// Keep saying "voice" this long after the last loud block (word endings, short gaps): 300 ms.
const VAD_HANGOVER_BLOCKS: u32 = 30;
/// How fast the floor follows the level up (it follows down at once): 2 dB/s.
const FLOOR_RISE_DB_PER_BLOCK: f32 = 0.02;
/// Below this a block is never voice (digital silence, a muted mic).
const VAD_MIN_DB: f32 = -80.0;
/// History kept for pre-roll and the idle path's delay.
const HISTORY: usize = 16;
/// Model time allowed per 10 ms block while waking. The output plays the raw mic for blocks later than
/// its buffer (20 ms by default), and three in a row switch to RNNoise for good.
const BURST_MS: f32 = 6.0;
/// Smoothing of the measured time per model call.
const CALL_EMA: f32 = 0.05;

/// Mean-square level of a block in dB (relative to full scale sine-free RMS); -120 for zeros.
pub fn block_db(x: &[f32]) -> f32 {
    let ms = x.iter().map(|&s| s * s).sum::<f32>() / x.len().max(1) as f32;
    10.0 * (ms + 1e-12).log10()
}

/// Energy VAD with a minimum-tracking noise floor and hangover.
#[derive(Debug, Clone)]
pub struct Vad {
    floor_db: f32,
    hang: u32,
    started: bool,
}

impl Default for Vad {
    fn default() -> Self {
        Self::new()
    }
}

impl Vad {
    pub fn new() -> Self {
        Self { floor_db: -120.0, hang: 0, started: false }
    }

    /// The tracked noise floor, dB.
    pub fn floor_db(&self) -> f32 {
        self.floor_db
    }

    /// Feed one block's level; true while there's voice (including the hangover).
    pub fn update_db(&mut self, db: f32) -> bool {
        // Digital silence (a stream starting with zeros, a muted mic) says nothing about the room: it
        // must not pull the floor down, or the slow rise would call everything voice for half a minute
        // (the real Fantech clip starts with zeros and did exactly that).
        if db >= VAD_MIN_DB {
            if !self.started {
                self.floor_db = db;
                self.started = true;
            }
            if db < self.floor_db {
                self.floor_db = db;
            } else {
                self.floor_db += FLOOR_RISE_DB_PER_BLOCK.min(db - self.floor_db);
            }
        }
        let loud = db > self.floor_db + VAD_THRESHOLD_DB && db > VAD_MIN_DB;
        if loud {
            self.hang = VAD_HANGOVER_BLOCKS;
        } else {
            self.hang = self.hang.saturating_sub(1);
        }
        loud || self.hang > 0
    }

    pub fn update(&mut self, block: &[f32]) -> bool {
        self.update_db(block_db(block))
    }
}

/// What one [`IdleGate::process`] call did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GateStep {
    pub idle: bool,
    /// Model calls made for this block (0 while idle, 1 normally, more when waking: pre-roll).
    pub model_calls: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// The model runs on every block.
    Active,
    /// The model is skipped.
    Idle,
    /// Voice is back but a slow model still has `unfed` blocks to catch up on.
    Waking { unfed: usize },
}

/// Skips the model during long silence; see the module docs.
pub struct IdleGate {
    vad: Vad,
    quiet_blocks: u32,
    after_blocks: u32,
    mode: Mode,
    /// Average time of one model call, ms (steady running).
    call_ms: f32,
    /// The model's delay, in blocks: the idle path is delayed the same so switching doesn't jump.
    delay: usize,
    /// Blocks fed to the model before the current one when waking.
    preroll: usize,
    history: [[f32; BLOCK_SIZE]; HISTORY],
    next: usize,
    stored: usize,
}

impl IdleGate {
    /// `model_delay_ms`: the model's algorithmic delay (`EngineKind::algorithmic_latency_ms`).
    pub fn new(model_delay_ms: f32) -> Self {
        let delay = ((model_delay_ms / 10.0).round().max(0.0) as usize).min(8);
        Self {
            vad: Vad::new(),
            quiet_blocks: 0,
            after_blocks: blocks_for(IDLE_AFTER_MS),
            mode: Mode::Active,
            call_ms: 0.0,
            delay,
            // Enough to refill the lookahead plus ~50 ms for the recurrent state to settle.
            preroll: (delay + 5).min(HISTORY - 1),
            history: [[0.0; BLOCK_SIZE]; HISTORY],
            next: 0,
            stored: 0,
        }
    }

    pub fn set_after_ms(&mut self, ms: f32) {
        self.after_blocks = blocks_for(ms);
    }

    pub fn is_idle(&self) -> bool {
        self.mode == Mode::Idle
    }

    /// `back` blocks before the current one (0 = current), if seen.
    fn past(&self, back: usize) -> Option<&[f32; BLOCK_SIZE]> {
        (back < self.stored).then(|| &self.history[(self.next + HISTORY - 1 - back) % HISTORY])
    }

    /// The idle path: the input `delay` blocks ago, turned down by `gain`.
    fn quiet_block(&self, gain: f32) -> [f32; BLOCK_SIZE] {
        let mut out = self.past(self.delay).copied().unwrap_or([0.0; BLOCK_SIZE]);
        out.iter_mut().for_each(|s| *s *= gain);
        out
    }

    /// Run one block. `enabled` false keeps the model on (and wakes it). `reduction_db` is the
    /// denoiser's maximum reduction (the idle path's level). `model` processes a block in place.
    pub fn process(
        &mut self,
        block: &mut [f32; BLOCK_SIZE],
        enabled: bool,
        reduction_db: f32,
        mut model: impl FnMut(&mut [f32; BLOCK_SIZE]),
    ) -> GateStep {
        self.history[self.next] = *block;
        self.next = (self.next + 1) % HISTORY;
        self.stored = (self.stored + 1).min(HISTORY);

        let voice = self.vad.update(block);
        self.quiet_blocks = if voice { 0 } else { self.quiet_blocks.saturating_add(1) };
        let want_idle = enabled && self.quiet_blocks >= self.after_blocks;
        let gain = 10f32.powf(-reduction_db.max(0.0) / 20.0);

        match (self.mode, want_idle) {
            (Mode::Active, false) => {
                let t = Instant::now();
                model(block);
                self.call_ms += (t.elapsed().as_secs_f32() * 1000.0 - self.call_ms) * CALL_EMA;
                GateStep { idle: false, model_calls: 1 }
            }
            (Mode::Active, true) => {
                let quiet = self.quiet_block(gain);
                model(block);
                crossfade(block, &quiet);
                self.mode = Mode::Idle;
                GateStep { idle: true, model_calls: 1 }
            }
            (Mode::Idle, true) => {
                *block = self.quiet_block(gain);
                GateStep { idle: true, model_calls: 0 }
            }
            (Mode::Waking { .. }, true) => {
                *block = self.quiet_block(1.0);
                crossfade(block, &self.quiet_block(gain));
                self.mode = Mode::Idle;
                GateStep { idle: true, model_calls: 0 }
            }
            (Mode::Idle, false) => self.wake(block, self.preroll.min(self.stored - 1) + 1, gain, model),
            (Mode::Waking { unfed }, false) => self.wake(block, unfed + 1, 1.0, model),
        }
    }

    /// Feed the model the `unfed` newest blocks (the last one is the current block), as many as fit
    /// the burst budget. All fed: fade to the model's output. If not, the delayed mic goes out at full
    /// level meanwhile (from `gain`), so the first syllable is heard, if not yet cleaned.
    fn wake(
        &mut self,
        block: &mut [f32; BLOCK_SIZE],
        unfed: usize,
        gain: f32,
        mut model: impl FnMut(&mut [f32; BLOCK_SIZE]),
    ) -> GateStep {
        let mut out = self.quiet_block(gain);
        let calls = unfed.min(self.calls_per_block());
        let mut fed = [0.0; BLOCK_SIZE];
        for back in (unfed - calls..unfed).rev() {
            fed = *self.past(back).expect("stored");
            model(&mut fed);
        }
        if calls == unfed {
            crossfade(&mut out, &fed);
            self.mode = Mode::Active;
        } else {
            crossfade(&mut out, &self.quiet_block(1.0));
            self.mode = Mode::Waking { unfed: unfed - calls };
        }
        *block = out;
        GateStep { idle: false, model_calls: calls as u32 }
    }

    /// Model calls that fit in `BURST_MS`; at least 2, or waking would never catch up.
    fn calls_per_block(&self) -> usize {
        ((BURST_MS / self.call_ms.max(0.001)) as usize).max(2)
    }
}

fn blocks_for(ms: f32) -> u32 {
    (ms.max(0.0) / 10.0).round() as u32
}

/// `from` becomes a linear fade from itself to `to` over the block.
pub(crate) fn crossfade(from: &mut [f32; BLOCK_SIZE], to: &[f32; BLOCK_SIZE]) {
    for (i, (a, b)) in from.iter_mut().zip(to).enumerate() {
        let t = (i + 1) as f32 / BLOCK_SIZE as f32;
        *a = *a * (1.0 - t) + *b * t;
    }
}

// ---------- room floor tracking (auto-adapt) ----------

/// Room this far from the preset's scan: "environment changed".
pub const ENV_CHANGE_DB: f32 = 10.0;
/// ...for this much non-speech time (20 s).
const ENV_SET_BLOCKS: u32 = 2000;
/// Back within this of the scan's floor...
const ENV_CLEAR_DB: f32 = 6.0;
/// ...for this long (5 s) clears it.
const ENV_CLEAR_BLOCKS: u32 = 500;
/// Without a scan floor in the preset, the first 20 s of non-speech set the baseline.
const LEARN_BLOCKS: u32 = 2000;
/// Smoothing of the floor estimate over non-speech blocks (time constant 3 s).
const FLOOR_EMA: f32 = 1.0 / 300.0;

/// What the tracker knows, for stats.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnvState {
    pub changed: bool,
    /// This block is background only: no voice, and the mic isn't muted.
    pub quiet: bool,
    /// The floor the preset assumed (its scan), or the one learned at the start of the run.
    pub baseline_db: Option<f32>,
    /// The room's floor now.
    pub floor_db: Option<f32>,
}

/// Slow noise-floor tracker with hysteresis. Runs on the input thread on raw (pre-gain) blocks, the
/// same signal Mic Scan measures. O(block), no allocation.
#[derive(Debug, Clone)]
pub struct FloorTracker {
    vad: Vad,
    estimate: Option<f32>,
    quiet_seen: u32,
    /// The preset's scan floor (bits of an f32; NaN = none), to notice changes.
    preset_bits: u32,
    baseline: Option<f32>,
    over: u32,
    under: u32,
    changed: bool,
}

impl Default for FloorTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl FloorTracker {
    pub fn new() -> Self {
        Self {
            vad: Vad::new(),
            estimate: None,
            quiet_seen: 0,
            preset_bits: f32::NAN.to_bits(),
            baseline: None,
            over: 0,
            under: 0,
            changed: false,
        }
    }

    /// The floor the active preset's scan measured (`ChainParams::room.floor_dbfs`), or `None`.
    /// A different value (new preset, quick re-tune) starts the comparison over.
    pub fn set_preset_floor(&mut self, floor: Option<f32>) {
        let bits = floor.unwrap_or(f32::NAN).to_bits();
        if bits == self.preset_bits {
            return;
        }
        self.preset_bits = bits;
        self.baseline = floor;
        self.quiet_seen = 0;
        self.over = 0;
        self.under = 0;
        self.changed = false;
    }

    pub fn update(&mut self, block: &[f32]) -> EnvState {
        let db = block_db(block);
        let voice = self.vad.update_db(db);
        // A muted mic (digital silence) isn't the room.
        let quiet = !voice && db >= VAD_MIN_DB;
        if quiet {
            self.estimate = Some(match self.estimate {
                None => db,
                Some(e) => e + (db - e) * FLOOR_EMA,
            });
            self.quiet_seen = self.quiet_seen.saturating_add(1);
            if self.baseline.is_none() && self.quiet_seen >= LEARN_BLOCKS {
                self.baseline = self.estimate;
            }
            if let (Some(b), Some(e)) = (self.baseline, self.estimate) {
                let off = (e - b).abs();
                if !self.changed {
                    if off >= ENV_CHANGE_DB {
                        self.over += 1;
                        if self.over >= ENV_SET_BLOCKS {
                            self.changed = true;
                            self.under = 0;
                        }
                    } else if off < ENV_CHANGE_DB - 2.0 {
                        self.over = 0;
                    }
                } else if off < ENV_CLEAR_DB {
                    self.under += 1;
                    if self.under >= ENV_CLEAR_BLOCKS {
                        self.changed = false;
                        self.over = 0;
                    }
                } else {
                    self.under = 0;
                }
            }
        }
        EnvState { changed: self.changed, quiet, baseline_db: self.baseline, floor_db: self.estimate }
    }
}

// ---------- noise before and after Cast ----------

/// Quiet blocks ignored at the start, while the model and the voice detector settle (0.5 s).
const METER_WARMUP: u32 = 50;
/// Lowest level counted: a gated output is silent, and its dB value would swamp the average.
const METER_MIN_DB: f32 = -100.0;

/// Background level of the mic and of Cast's output, over the same non-speech blocks, so their
/// difference is what Cast removes. Runs on the output thread. O(block), no allocation.
#[derive(Debug, Clone, Default)]
pub struct NoiseMeter {
    seen: u32,
    levels: Option<(f32, f32)>,
}

impl NoiseMeter {
    /// `mic`: raw mic, delayed to line up with `out`. `out`: Cast's output. `quiet`: no voice in this
    /// block. `gain_db`: level Cast added on purpose (input gain, makeup, AGC), taken back out.
    /// Returns (mic, output) in dBFS, or `None` until known.
    pub fn update(&mut self, mic: &[f32], out: &[f32], quiet: bool, gain_db: f32) -> Option<(f32, f32)> {
        let mic_db = block_db(mic);
        // Digital silence (a muted mic, a stream just started) isn't background noise.
        if quiet && mic_db >= VAD_MIN_DB {
            self.seen = self.seen.saturating_add(1);
            if self.seen > METER_WARMUP {
                let out_db = (block_db(out) - gain_db).max(METER_MIN_DB);
                self.levels = Some(match self.levels {
                    None => (mic_db, out_db),
                    Some((m, o)) => {
                        // A plain average first, then the slow one: right from the first second.
                        let a = FLOOR_EMA.max(1.0 / (self.seen - METER_WARMUP) as f32);
                        (m + (mic_db - m) * a, o + (out_db - o) * a)
                    }
                });
            }
        }
        self.levels
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// White noise at `db` (RMS, dBFS) for `n` samples.
    pub(crate) fn noise(seed: &mut u32, db: f32, n: usize) -> Vec<f32> {
        let amp = 10f32.powf(db / 20.0) * 3f32.sqrt(); // uniform [-a, a] has RMS a/sqrt(3)
        (0..n)
            .map(|_| {
                *seed ^= *seed << 13;
                *seed ^= *seed >> 17;
                *seed ^= *seed << 5;
                ((*seed as f32 / u32::MAX as f32) * 2.0 - 1.0) * amp
            })
            .collect()
    }

    /// Voice-like: a 140 Hz harmonic tone with syllables (4 per second) and short gaps, at ~`db` RMS
    /// while sounding, on top of `noise_db` background.
    pub(crate) fn speech(seed: &mut u32, db: f32, noise_db: f32, secs: f32) -> Vec<f32> {
        let n = (secs * 48_000.0) as usize;
        let bg = noise(seed, noise_db, n);
        let amp = 10f32.powf(db / 20.0) * 2f32.sqrt() / 1.6;
        (0..n)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                let syllable = (t * 4.0).fract();
                let env = if syllable < 0.7 { (syllable / 0.7 * std::f32::consts::PI).sin() } else { 0.0 };
                let tone: f32 = (1..=4).map(|h| (2.0 * std::f32::consts::PI * 140.0 * h as f32 * t).sin() / h as f32).sum();
                amp * env * tone + bg[i]
            })
            .collect()
    }

    fn blocks(x: &[f32]) -> impl Iterator<Item = [f32; BLOCK_SIZE]> + '_ {
        x.as_chunks::<BLOCK_SIZE>().0.iter().copied()
    }

    #[test]
    fn vad_hears_speech_and_not_steady_noise() {
        let mut seed = 7;
        let mut vad = Vad::new();
        let room = noise(&mut seed, -60.0, 48_000);
        let quiet: Vec<bool> = blocks(&room).map(|b| vad.update(&b)).collect();
        assert!(quiet[40..].iter().all(|v| !v), "steady room noise is not voice");

        let talk = speech(&mut seed, -25.0, -60.0, 3.0);
        let voiced = blocks(&talk).map(|b| vad.update(&b)).filter(|v| *v).count();
        assert!(voiced as f32 > 0.8 * 300.0, "talking is voice ({voiced}/300 blocks)");

        // After talking stops: voice for the hangover, then silence.
        let after: Vec<bool> = blocks(&noise(&mut seed, -60.0, 48_000)).map(|b| vad.update(&b)).collect();
        assert!(after[VAD_HANGOVER_BLOCKS as usize + 2..].iter().all(|v| !v));
    }

    #[test]
    fn vad_adapts_to_a_louder_room() {
        let mut seed = 3;
        let mut vad = Vad::new();
        for b in blocks(&noise(&mut seed, -65.0, 48_000)) {
            vad.update(&b);
        }
        // A fan turns on, 20 dB louder: voice at first (safe: the model keeps running), learned within ~10 s.
        let fan: Vec<bool> = blocks(&noise(&mut seed, -45.0, 15 * 48_000)).map(|b| vad.update(&b)).collect();
        assert!(fan[0]);
        assert!(fan[1200..].iter().all(|v| !v), "adapted by 12 s");
    }

    #[test]
    fn vad_ignores_digital_silence() {
        let mut vad = Vad::new();
        assert!(!vad.update(&[0.0; BLOCK_SIZE]));
        assert!(!vad.update(&[1e-6; BLOCK_SIZE]));
    }

    #[test]
    fn leading_zeros_do_not_drag_the_floor_down() {
        // Like the real Fantech clip: the stream starts with exact zeros, then a -55 dB room.
        let mut seed = 13;
        let mut vad = Vad::new();
        for _ in 0..20 {
            vad.update(&[0.0; BLOCK_SIZE]);
        }
        let room: Vec<bool> = blocks(&noise(&mut seed, -55.0, 2 * 48_000)).map(|b| vad.update(&b)).collect();
        assert!(room.iter().all(|v| !v), "the room right after the zeros is not voice");
        assert!((vad.floor_db() + 55.0).abs() < 2.0, "floor {}", vad.floor_db());

        let mut t = FloorTracker::new();
        t.set_preset_floor(Some(-55.0));
        for _ in 0..500 {
            t.update(&[0.0; BLOCK_SIZE]);
        }
        let s = feed(&mut t, &mut seed, -55.0, 2.0);
        assert!((s.last().unwrap().floor_db.unwrap() + 55.0).abs() < 1.5, "muted stretch ignored");
    }

    /// A stand-in for a model with `delay` blocks of latency: outputs its input `delay` blocks late.
    struct DelayModel {
        queue: std::collections::VecDeque<[f32; BLOCK_SIZE]>,
        calls: u32,
    }

    impl DelayModel {
        fn new(delay: usize) -> Self {
            Self { queue: std::iter::repeat_n([0.0; BLOCK_SIZE], delay).collect(), calls: 0 }
        }
        fn run(&mut self, b: &mut [f32; BLOCK_SIZE]) {
            self.queue.push_back(*b);
            *b = self.queue.pop_front().unwrap();
            self.calls += 1;
        }
    }

    #[test]
    fn idles_after_the_silence_and_wakes_on_the_first_voice_block() {
        let mut seed = 11;
        let mut gate = IdleGate::new(30.0);
        let mut model = DelayModel::new(3);
        let room = noise(&mut seed, -60.0, 3 * 48_000);
        let mut entered = None;
        for (i, mut b) in blocks(&room).enumerate() {
            let step = gate.process(&mut b, true, 30.0, |x| model.run(x));
            if step.idle && entered.is_none() {
                entered = Some(i);
            }
        }
        // Quiet from the first block: idle once 150 quiet blocks have passed.
        assert_eq!(entered, Some(149));
        assert!(gate.is_idle());
        let calls_idle = model.calls;
        assert_eq!(calls_idle, 150, "no model calls while idle");

        let mut first = speech(&mut seed, -25.0, -60.0, 0.1);
        first[..BLOCK_SIZE].iter_mut().for_each(|s| *s *= 4.0); // a clear onset in the first block
        let mut b: [f32; BLOCK_SIZE] = first[..BLOCK_SIZE].try_into().unwrap();
        let step = gate.process(&mut b, true, 30.0, |x| model.run(x));
        assert!(!step.idle, "woke on the first voiced block");
        assert_eq!(step.model_calls, 9, "8 blocks of pre-roll + this one");
    }

    /// Input with silences and speech, run through a pure-delay model and a 0 dB idle path: the output
    /// must be the input delayed by the model's latency, through entering and leaving idle, sample for
    /// sample. Returns the most model calls made for one block.
    fn assert_transparent(call_ms: f32) -> u32 {
        let mut seed = 5;
        let mut input = noise(&mut seed, -60.0, 2 * 48_000);
        input.extend(speech(&mut seed, -25.0, -60.0, 1.0));
        input.extend(noise(&mut seed, -60.0, 2 * 48_000));
        let mut gate = IdleGate::new(30.0);
        let mut model = DelayModel::new(3);
        let mut out = Vec::new();
        let (mut idled, mut most) = (0, 0);
        for mut b in blocks(&input) {
            gate.call_ms = call_ms; // as if measured
            let step = gate.process(&mut b, true, 0.0, |x| model.run(x));
            idled += step.idle as usize;
            most = most.max(step.model_calls);
            out.extend_from_slice(&b);
        }
        assert!(idled > 50, "went idle in the silences ({idled} blocks)");
        let d = 3 * BLOCK_SIZE;
        for i in d..out.len() {
            assert!((out[i] - input[i - d]).abs() < 1e-6, "sample {i}: {} vs {}", out[i], input[i - d]);
        }
        most
    }

    #[test]
    fn with_no_reduction_idle_is_transparent_so_nothing_is_lost_or_clicks() {
        assert_eq!(assert_transparent(0.15), 9, "a fast model catches up within one block");
    }

    #[test]
    fn a_slow_model_catches_up_over_several_blocks() {
        // DPDFNet-2: ~3 ms per call. Nine calls at once would miss the output's deadline.
        assert_eq!(assert_transparent(3.0), 2);
    }

    #[test]
    fn while_a_slow_model_catches_up_the_voice_is_heard_at_full_level() {
        let mut seed = 17;
        let mut gate = IdleGate::new(0.0);
        for mut b in blocks(&noise(&mut seed, -60.0, 3 * 48_000)) {
            gate.process(&mut b, true, 30.0, |_| {});
        }
        assert!(gate.is_idle());
        gate.call_ms = 3.0;
        let talk = noise(&mut seed, -20.0, 10 * BLOCK_SIZE);
        let steps: Vec<(f32, GateStep)> = blocks(&talk)
            .map(|mut b| {
                let step = gate.process(&mut b, true, 30.0, |x| x.fill(0.0));
                (block_db(&b), step)
            })
            .collect();
        assert!(steps.iter().all(|(_, s)| !s.idle && s.model_calls <= 2));
        assert!((steps[1].0 + 20.0).abs() < 1.0, "mic at full level while catching up: {}", steps[1].0);
        assert_eq!(steps[5].0, block_db(&[0.0; BLOCK_SIZE]), "then the model's output");
        assert_eq!(steps[6].1.model_calls, 1);
    }

    #[test]
    fn idle_path_is_turned_down_by_the_reduction() {
        let mut seed = 9;
        let mut gate = IdleGate::new(0.0);
        let room = noise(&mut seed, -50.0, 3 * 48_000);
        let mut last = [0.0; BLOCK_SIZE];
        for mut b in blocks(&room) {
            gate.process(&mut b, true, 20.0, |_| {});
            last = b;
        }
        assert!(gate.is_idle());
        assert!((block_db(&last) - (-70.0)).abs() < 1.5, "{}", block_db(&last));
    }

    #[test]
    fn disabled_never_idles() {
        let mut seed = 2;
        let mut gate = IdleGate::new(30.0);
        for mut b in blocks(&noise(&mut seed, -60.0, 3 * 48_000)) {
            assert!(!gate.process(&mut b, false, 30.0, |_| {}).idle);
        }
    }

    fn feed(t: &mut FloorTracker, seed: &mut u32, db: f32, secs: f32) -> Vec<EnvState> {
        blocks(&noise(seed, db, (secs * 48_000.0) as usize)).map(|b| t.update(&b)).collect()
    }

    #[test]
    fn floor_tracker_flags_a_lasting_change_with_hysteresis() {
        let mut seed = 21;
        let mut t = FloorTracker::new();
        t.set_preset_floor(Some(-60.0));
        let s = feed(&mut t, &mut seed, -60.0, 30.0);
        assert!(s.iter().all(|e| !e.changed));
        assert!((s.last().unwrap().floor_db.unwrap() + 60.0).abs() < 1.5);

        // Room 15 dB louder: not flagged within 20 s, flagged within ~35 s (VAD + EMA settling + 20 s).
        let s = feed(&mut t, &mut seed, -45.0, 40.0);
        let first = s.iter().position(|e| e.changed).expect("flagged");
        assert!(first > 2000, "not before 20 s ({first})");
        assert!(first < 3500, "within 35 s ({first})");
        let last = s.last().unwrap();
        assert_eq!(last.baseline_db, Some(-60.0));
        assert!((last.floor_db.unwrap() + 45.0).abs() < 1.5);

        // 8 dB louder than the scan: still flagged (needs < 6 dB to clear).
        let s = feed(&mut t, &mut seed, -52.0, 20.0);
        assert!(s.last().unwrap().changed);
        // Back to normal: clears.
        let s = feed(&mut t, &mut seed, -60.0, 30.0);
        assert!(!s.last().unwrap().changed);
    }

    #[test]
    fn floor_tracker_ignores_small_changes_and_learns_without_a_scan() {
        let mut seed = 22;
        let mut t = FloorTracker::new();
        let s = feed(&mut t, &mut seed, -62.0, 25.0);
        let learned = s.last().unwrap().baseline_db.expect("learned after 20 s");
        assert!((learned + 62.0).abs() < 1.5);
        let s = feed(&mut t, &mut seed, -55.0, 60.0); // 7 dB: below the 10 dB bar
        assert!(s.iter().all(|e| !e.changed));
        // A new preset floor (quick re-tune) resets the comparison.
        t.set_preset_floor(Some(-55.0));
        let s = feed(&mut t, &mut seed, -55.0, 5.0);
        assert!(!s.last().unwrap().changed);
        assert_eq!(s.last().unwrap().baseline_db, Some(-55.0));
    }

    #[test]
    fn noise_meter_shows_the_reduction_not_the_gain() {
        let mut seed = 41;
        let mut m = NoiseMeter::default();
        let gain = 12.0;
        let mut last = None;
        for b in blocks(&noise(&mut seed, -50.0, 3 * 48_000)) {
            // 20 dB of noise removal, then 12 dB of gain on top.
            let out = b.map(|s| s * 10f32.powf((gain - 20.0) / 20.0));
            last = m.update(&b, &out, true, gain);
        }
        let (mic, out) = last.unwrap();
        assert!((mic + 50.0).abs() < 0.5, "{mic}");
        assert!((out - mic + 20.0).abs() < 0.1, "20 dB less noise, whatever the gain: {}", out - mic);
    }

    #[test]
    fn noise_meter_ignores_voice_and_digital_silence() {
        let mut seed = 42;
        let mut m = NoiseMeter::default();
        let loud = [0.5; BLOCK_SIZE];
        for _ in 0..200 {
            assert_eq!(m.update(&loud, &loud, false, 0.0), None, "voice: nothing known yet");
            assert_eq!(m.update(&[0.0; BLOCK_SIZE], &loud, true, 0.0), None, "muted mic");
        }
        for b in blocks(&noise(&mut seed, -55.0, 48_000)) {
            m.update(&b, &[0.0; BLOCK_SIZE], true, 0.0);
        }
        let known = m.update(&loud, &loud, false, 0.0).unwrap();
        assert!((known.0 + 55.0).abs() < 1.0);
        assert_eq!(known.1, METER_MIN_DB, "a fully gated output reads as the bottom, not -infinity");
    }
}
