//! The chain stages. Each works on a 10 ms block in place and reports how much it is doing.

use super::params::{self, ChainParams};
use super::{compress_gain_db, db_to_gain, gain_to_db, time_coef, Biquad, Follower, Smoothed, FS};
use crate::BLOCK_SIZE;

const BUTTERWORTH_Q: f32 = std::f32::consts::FRAC_1_SQRT_2;

pub(crate) type Block = [f32; BLOCK_SIZE];

// ---------- live changes without clicks ----------

/// A stage whose settings can change while it runs.
pub(crate) trait Stage: Copy {
    /// Process a block; returns how much the stage reduced (dB, 0 for plain filters).
    fn run(&mut self, block: &mut Block) -> f32;
}

/// Runs a stage and, for the first block after a settings change, fades from the old settings to
/// the new ones (10 ms). Filters shift phase and hold state, so switching one on or off, or moving
/// it far, in a single sample is a step in the waveform: a click.
pub(crate) struct Faded<S> {
    now: S,
    /// The stage as it was before the change, while a fade is due.
    old: Option<S>,
    /// False until the first block: nothing is playing yet, so nothing to fade from.
    running: bool,
}

impl<S: Stage> Faded<S> {
    pub fn new(stage: S) -> Self {
        Self { now: stage, old: None, running: false }
    }
    pub fn configure(&mut self, change: impl FnOnce(&mut S)) {
        if self.running && self.old.is_none() {
            self.old = Some(self.now);
        }
        change(&mut self.now);
    }
    pub fn process(&mut self, block: &mut Block) -> f32 {
        self.running = true;
        let Some(mut old) = self.old.take() else { return self.now.run(block) };
        let mut before = *block;
        old.run(&mut before);
        let reduction = self.now.run(block);
        for (i, (s, b)) in block.iter_mut().zip(&before).enumerate() {
            let w = (i + 1) as f32 / BLOCK_SIZE as f32;
            *s = b + w * (*s - b);
        }
        reduction
    }
}

// ---------- stage 1 + 2: input gain, high-pass, hum ----------

pub(crate) struct InputGain {
    gain: Smoothed,
}

impl InputGain {
    pub fn new() -> Self {
        Self { gain: Smoothed::new(1.0, 20.0) }
    }
    pub fn configure(&mut self, p: &ChainParams) {
        self.gain.target = db_to_gain(p.input_gain_db);
    }
    pub fn process(&mut self, block: &mut Block) {
        block.iter_mut().for_each(|s| *s *= self.gain.next());
    }
}

/// 24 dB/octave Butterworth high-pass (two biquads).
#[derive(Clone, Copy)]
pub(crate) struct Highpass {
    enabled: bool,
    filters: [Biquad; 2],
}

impl Highpass {
    pub fn new() -> Self {
        Self { enabled: false, filters: [Biquad::identity(); 2] }
    }
    pub fn configure(&mut self, p: &params::Highpass) {
        if p.enabled && !self.enabled {
            self.filters.iter_mut().for_each(Biquad::reset);
        }
        self.enabled = p.enabled;
        // Q values of a 4th-order Butterworth.
        self.filters[0].retune(Biquad::highpass(p.hz, 0.541_196_1));
        self.filters[1].retune(Biquad::highpass(p.hz, 1.306_563));
    }
    pub fn process(&mut self, block: &mut Block) {
        if !self.enabled {
            return;
        }
        for s in block.iter_mut() {
            let first = self.filters[0].process(*s);
            *s = self.filters[1].process(first);
        }
    }
}

impl Stage for Highpass {
    fn run(&mut self, block: &mut Block) -> f32 {
        self.process(block);
        0.0
    }
}

pub(crate) const MAX_HUM_HARMONICS: usize = 8;

#[derive(Clone, Copy)]
pub(crate) struct HumNotches {
    count: usize,
    filters: [Biquad; MAX_HUM_HARMONICS],
}

impl HumNotches {
    pub fn new() -> Self {
        Self { count: 0, filters: [Biquad::identity(); MAX_HUM_HARMONICS] }
    }
    pub fn configure(&mut self, p: &params::Hum) {
        let running = self.count;
        self.count = if p.enabled { (p.harmonics as usize).min(MAX_HUM_HARMONICS) } else { 0 };
        self.filters.iter_mut().skip(running).for_each(Biquad::reset);
        for (i, f) in self.filters.iter_mut().enumerate().take(self.count) {
            f.retune(Biquad::notch(p.mains_hz * (i + 1) as f32, 30.0));
        }
    }
    pub fn process(&mut self, block: &mut Block) {
        for f in &mut self.filters[..self.count] {
            block.iter_mut().for_each(|s| *s = f.process(*s));
        }
    }
}

impl Stage for HumNotches {
    fn run(&mut self, block: &mut Block) -> f32 {
        self.process(block);
        0.0
    }
}

// ---------- stage 7: expander ----------

pub(crate) struct Expander {
    p: params::Expander,
    detector: Follower,
    gain_db: f32,
    open: f32,
    close: f32,
    hold: u32,
    hold_left: u32,
}

impl Expander {
    pub fn new() -> Self {
        Self {
            p: params::Expander::default(),
            detector: Follower::new(1.0, 30.0),
            gain_db: 0.0,
            open: time_coef(1.0),
            close: time_coef(150.0),
            hold: (0.06 * FS) as u32,
            hold_left: 0,
        }
    }
    pub fn configure(&mut self, p: &params::Expander) {
        self.p = *p;
        self.close = time_coef(p.release_ms);
    }
    /// Returns the largest reduction in this block (dB, >= 0).
    pub fn process(&mut self, block: &mut Block) -> f32 {
        if !self.p.enabled {
            // Switched off: let go at the release speed (a jump back to full level clicks).
            let most = -self.gain_db;
            if self.gain_db < 0.0 {
                for s in block.iter_mut() {
                    self.gain_db *= self.close;
                    *s *= db_to_gain(self.gain_db);
                }
                if self.gain_db > -0.01 {
                    self.gain_db = 0.0;
                }
            }
            return most;
        }
        let mut most = 0.0f32;
        for s in block.iter_mut() {
            let level = gain_to_db(self.detector.process(s.abs()));
            let target = if level >= self.p.threshold_db {
                0.0
            } else {
                ((level - self.p.threshold_db) * (self.p.ratio - 1.0)).max(-self.p.range_db)
            };
            if target >= self.gain_db {
                self.gain_db = target + self.open * (self.gain_db - target);
                self.hold_left = self.hold;
            } else if self.hold_left > 0 {
                self.hold_left -= 1;
            } else {
                self.gain_db = target + self.close * (self.gain_db - target);
            }
            most = most.max(-self.gain_db);
            *s *= db_to_gain(self.gain_db);
        }
        most
    }
}

// ---------- stages 8 and 10: split-band dynamics (plosives, sibilance) ----------

/// Linkwitz-Riley (4th order) crossover: low and high stay in phase and sum to a flat
/// magnitude, so turning one side down never makes a phase notch around the crossover.
#[derive(Clone, Copy)]
struct Crossover {
    low: [Biquad; 2],
    high: [Biquad; 2],
}

impl Crossover {
    fn new(hz: f32) -> Self {
        let mut c = Self { low: [Biquad::identity(); 2], high: [Biquad::identity(); 2] };
        c.retune(hz);
        c
    }
    fn retune(&mut self, hz: f32) {
        for f in &mut self.low {
            f.retune(Biquad::lowpass(hz, BUTTERWORTH_Q));
        }
        for f in &mut self.high {
            f.retune(Biquad::highpass(hz, BUTTERWORTH_Q));
        }
    }
    fn reset(&mut self) {
        self.low.iter_mut().chain(&mut self.high).for_each(Biquad::reset);
    }
    #[inline]
    fn split(&mut self, x: f32) -> (f32, f32) {
        let low = self.low[0].process(x);
        let low = self.low[1].process(low);
        let high = self.high[0].process(x);
        let high = self.high[1].process(high);
        (low, high)
    }
}

/// Turns one side of a crossover down when it gets loud; the other side is untouched.
#[derive(Clone, Copy)]
struct SplitBand {
    crossover: Crossover,
    /// Which side is dynamic.
    dynamic_low: bool,
    detector: Follower,
    /// When set, react to how far the band jumps above its own recent level (a slow follower)
    /// instead of its absolute level, once it is above `threshold_db` and well above the rest of
    /// the voice (the second follower).
    baseline: Option<(Follower, Follower)>,
    threshold_db: f32,
    ratio: f32,
    max_reduction_db: f32,
}

/// Jump above the recent level (dB) at which the plosive tamer starts working.
const PLOSIVE_JUMP_DB: f32 = 8.0;
/// A pop is nearly all lows; a deep voice starting a word jumps too, but its harmonics jump with
/// it. The tamer fades in from this far above the rest of the voice, over the next 6 dB.
const PLOSIVE_OVER_REST_DB: f32 = 3.0;
const PLOSIVE_FADE_DB: f32 = 6.0;
const PLOSIVE_ATTACK_MS: f32 = 0.5;
const PLOSIVE_RELEASE_MS: f32 = 40.0;

impl SplitBand {
    fn new(hz: f32, dynamic_low: bool, attack_ms: f32, release_ms: f32, ratio: f32) -> Self {
        Self {
            crossover: Crossover::new(hz),
            dynamic_low,
            detector: Follower::new(attack_ms, release_ms),
            baseline: None,
            threshold_db: 0.0,
            ratio,
            max_reduction_db: 0.0,
        }
    }

    fn process(&mut self, block: &mut Block) -> f32 {
        let mut most = 0.0f32;
        for s in block.iter_mut() {
            let (low, high) = self.crossover.split(*s);
            let (band, rest) = if self.dynamic_low { (low, high) } else { (high, low) };
            let level = gain_to_db(self.detector.process(band.abs()));
            let g = match &mut self.baseline {
                None => compress_gain_db(level, self.threshold_db, self.ratio, 4.0),
                Some((slow, others)) => {
                    let recent = gain_to_db(slow.process(band.abs()));
                    let over = level - gain_to_db(others.process(rest.abs()));
                    if level > self.threshold_db {
                        let pop = ((over - PLOSIVE_OVER_REST_DB) / PLOSIVE_FADE_DB).clamp(0.0, 1.0);
                        let jump = compress_gain_db(level - recent, PLOSIVE_JUMP_DB, self.ratio, 4.0);
                        pop * jump.max(-self.max_reduction_db)
                    } else {
                        0.0
                    }
                }
            }
            .max(-self.max_reduction_db);
            most = most.max(-g);
            *s = rest + band * db_to_gain(g);
        }
        most
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Plosive {
    enabled: bool,
    inner: SplitBand,
}

impl Plosive {
    pub fn new() -> Self {
        let mut inner = SplitBand::new(150.0, true, PLOSIVE_ATTACK_MS, PLOSIVE_RELEASE_MS, 8.0);
        inner.baseline = Some((Follower::new(200.0, 200.0), Follower::new(PLOSIVE_ATTACK_MS, PLOSIVE_RELEASE_MS)));
        Self { enabled: false, inner }
    }
    pub fn configure(&mut self, p: &params::Plosive) {
        if p.enabled && !self.enabled {
            self.inner.crossover.reset();
        }
        self.enabled = p.enabled;
        self.inner.crossover.retune(p.cutoff_hz);
        self.inner.threshold_db = p.threshold_db;
        self.inner.max_reduction_db = p.max_reduction_db;
    }
    pub fn process(&mut self, block: &mut Block) -> f32 {
        if self.enabled {
            self.inner.process(block)
        } else {
            0.0
        }
    }
}

impl Stage for Plosive {
    fn run(&mut self, block: &mut Block) -> f32 {
        self.process(block)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Deesser {
    enabled: bool,
    inner: SplitBand,
}

impl Deesser {
    pub fn new() -> Self {
        Self { enabled: false, inner: SplitBand::new(5500.0, false, 1.0, 60.0, 4.0) }
    }
    pub fn configure(&mut self, p: &params::Deesser) {
        if p.enabled && !self.enabled {
            self.inner.crossover.reset();
        }
        self.enabled = p.enabled;
        self.inner.crossover.retune(p.freq_hz);
        self.inner.threshold_db = p.threshold_db;
        self.inner.max_reduction_db = p.max_reduction_db;
    }
    pub fn process(&mut self, block: &mut Block) -> f32 {
        if self.enabled {
            self.inner.process(block)
        } else {
            0.0
        }
    }
}

impl Stage for Deesser {
    fn run(&mut self, block: &mut Block) -> f32 {
        self.process(block)
    }
}

// ---------- stage 9 + 11b: EQ bands ----------

/// A fixed set of EQ bands; bands at 0 dB are skipped.
#[derive(Clone, Copy)]
pub(crate) struct EqBank<const N: usize> {
    filters: [Biquad; N],
    active: [bool; N],
}

impl<const N: usize> EqBank<N> {
    pub fn new() -> Self {
        Self { filters: [Biquad::identity(); N], active: [false; N] }
    }
    fn set(&mut self, i: usize, db: f32, design: Biquad) {
        let active = db.abs() > 0.01;
        if active && !self.active[i] {
            self.filters[i].reset();
        }
        self.active[i] = active;
        self.filters[i].retune(design);
    }
    pub fn process(&mut self, block: &mut Block) {
        for (f, _) in self.filters.iter_mut().zip(self.active).filter(|(_, a)| *a) {
            block.iter_mut().for_each(|s| *s = f.process(*s));
        }
    }
}

impl<const N: usize> Stage for EqBank<N> {
    fn run(&mut self, block: &mut Block) -> f32 {
        self.process(block);
        0.0
    }
}

pub(crate) fn configure_eq(bank: &mut EqBank<5>, p: &params::Eq) {
    let on = |db: f32| if p.enabled { db } else { 0.0 };
    bank.set(0, on(p.boom_db), Biquad::peaking(150.0, 1.0, on(p.boom_db)));
    bank.set(1, on(p.mud_db), Biquad::peaking(300.0, 1.0, on(p.mud_db)));
    bank.set(2, on(p.box_db), Biquad::peaking(800.0, 1.2, on(p.box_db)));
    bank.set(3, on(p.harsh_db), Biquad::peaking(3500.0, 1.5, on(p.harsh_db)));
    bank.set(4, on(p.air_db), Biquad::high_shelf(10_000.0, on(p.air_db)));
}

pub(crate) fn configure_tone(bank: &mut EqBank<2>, p: &params::Tone) {
    bank.set(0, p.warmth_db, Biquad::low_shelf(180.0, p.warmth_db));
    bank.set(1, p.presence_db, Biquad::peaking(4000.0, 0.9, p.presence_db));
}

// ---------- stage 11a: compressor ----------

pub(crate) struct Compressor {
    p: params::Compressor,
    /// Mean-square level over ~5 ms.
    rms: Follower,
    gain_db: f32,
    attack: f32,
    release: f32,
    makeup: Smoothed,
}

impl Compressor {
    pub fn new() -> Self {
        let p = params::Compressor::default();
        Self {
            p,
            rms: Follower::new(5.0, 5.0),
            gain_db: 0.0,
            attack: time_coef(p.attack_ms),
            release: time_coef(p.release_ms),
            makeup: Smoothed::new(1.0, 20.0),
        }
    }
    pub fn configure(&mut self, p: &params::Compressor) {
        self.p = *p;
        self.attack = time_coef(p.attack_ms);
        self.release = time_coef(p.release_ms);
        self.makeup.target = if p.enabled { db_to_gain(p.makeup_db) } else { 1.0 };
    }
    pub fn process(&mut self, block: &mut Block) -> f32 {
        let mut most = 0.0f32;
        for s in block.iter_mut() {
            let target = if self.p.enabled {
                let level = 10.0 * self.rms.process(*s * *s).max(1e-12).log10();
                compress_gain_db(level, self.p.threshold_db, self.p.ratio, self.p.knee_db)
            } else {
                0.0
            };
            let c = if target < self.gain_db { self.attack } else { self.release };
            self.gain_db = target + c * (self.gain_db - target);
            most = most.max(-self.gain_db);
            *s *= db_to_gain(self.gain_db) * self.makeup.next();
        }
        most
    }
}

// ---------- level estimates that got stuck too high ----------

/// Breath control and AGC ignore sounds far below the speaking level they learned. If that level
/// is wrong (a bump against the mic, or the mic was turned down since), the voice itself is
/// ignored from then on. This watches what gets ignored and says when it is a voice after all.
#[derive(Default)]
struct Relearn {
    /// Ignored blocks with sound in them, and their running level.
    sound: u32,
    level_db: f32,
    /// Times the sound came back after a dip: words. Steady noise has none.
    words: u32,
    dipped: bool,
}

/// 10 s of ignored sound in at least 5 words, with none of the voice we know in between (that
/// starts the count again). Long, so a TV heard while the user listens rarely counts.
const RELEARN_BLOCKS: u32 = 1000;
const RELEARN_WORDS: u32 = 5;

impl Relearn {
    /// One ignored block. `sound`: it could be voice (not near-silence). Returns the level to
    /// start over from.
    fn ignored(&mut self, level_db: f32, sound: bool) -> Option<f32> {
        if sound {
            self.level_db = if self.sound == 0 { level_db } else { self.level_db + 0.05 * (level_db - self.level_db) };
            self.sound += 1;
        }
        if self.sound == 0 {
            return None;
        }
        if !sound || level_db < self.level_db - 10.0 {
            self.dipped = true;
        } else if self.dipped {
            self.dipped = false;
            self.words += 1;
        }
        (self.sound >= RELEARN_BLOCKS && self.words >= RELEARN_WORDS).then_some(self.level_db)
    }
}

// ---------- stage 12: breath control ----------

/// Breaths are quiet, noise-like (many zero crossings) and well below the speaking level.
pub(crate) struct Breath {
    enabled: bool,
    reduction_db: f32,
    speech_db: f32,
    relearn: Relearn,
    gain_db: f32,
    attack: f32,
    release: f32,
}

impl Breath {
    pub fn new() -> Self {
        Self {
            enabled: false,
            reduction_db: 6.0,
            speech_db: -30.0,
            relearn: Relearn::default(),
            gain_db: 0.0,
            attack: time_coef(15.0),
            release: time_coef(80.0),
        }
    }
    pub fn configure(&mut self, p: &params::Breath) {
        self.enabled = p.enabled;
        self.reduction_db = p.reduction_db;
    }
    /// Returns true if this block was treated as a breath.
    pub fn process(&mut self, block: &mut Block) -> bool {
        let ms = block.iter().map(|s| s * s).sum::<f32>() / BLOCK_SIZE as f32;
        let level = 10.0 * ms.max(1e-12).log10();
        let crossings = block.windows(2).filter(|w| (w[0] >= 0.0) != (w[1] >= 0.0)).count();
        let zcr = crossings as f32 / BLOCK_SIZE as f32;

        // Track how loud speech is (blocks near or above the running estimate).
        if level > -50.0 && level > self.speech_db - 12.0 {
            self.speech_db += 0.05 * (level - self.speech_db);
            self.relearn = Relearn::default();
        } else if let Some(db) = self.relearn.ignored(level, level > -50.0 && zcr < 0.2) {
            self.speech_db = db;
            self.relearn = Relearn::default();
        }
        let breath = self.enabled && level < self.speech_db - 15.0 && level > -65.0 && zcr > 0.2;
        let target = if breath { -self.reduction_db } else { 0.0 };
        for s in block.iter_mut() {
            let c = if target < self.gain_db { self.attack } else { self.release };
            self.gain_db = target + c * (self.gain_db - target);
            *s *= db_to_gain(self.gain_db);
        }
        breath
    }
}

// ---------- stage 13: speech-only AGC ----------

pub(crate) struct Agc {
    p: params::Agc,
    k: [Biquad; 2],
    /// Speech loudness estimate (LUFS), only updated while talking.
    speech_lufs: Option<f32>,
    relearn: Relearn,
    gain_db: f32,
    /// Blocks of speech heard so far (saturates); the first ones use the fast-start settings.
    speech_blocks: u32,
}

/// Fastest the AGC moves once settled: 6 dB per second.
const AGC_SLEW_DB_PER_BLOCK: f32 = 6.0 * BLOCK_SIZE as f32 / FS;
/// Fast start: for the first 1.5 s of speech, move up to 30 dB/s and measure over 0.5 s, so
/// the level is right within about a second instead of ~15.
const AGC_FAST_START_BLOCKS: u32 = 150;
const AGC_FAST_SLEW_DB_PER_BLOCK: f32 = 30.0 * BLOCK_SIZE as f32 / FS;
/// Until this much speech (200 ms) the first estimate may be a bump, so half a second of anything
/// quieter replaces it.
const AGC_UNSURE_BLOCKS: u32 = 20;
const AGC_UNSURE_IGNORED: u32 = 50;
const AGC_SETTLED_WINDOW_S: f32 = 3.0;
const AGC_FAST_WINDOW_S: f32 = 0.5;

impl Agc {
    pub fn new() -> Self {
        Self {
            p: params::Agc::default(),
            k: Biquad::k_weighting(),
            speech_lufs: None,
            relearn: Relearn::default(),
            gain_db: 0.0,
            speech_blocks: 0,
        }
    }
    pub fn configure(&mut self, p: &params::Agc) {
        self.p = *p;
    }
    /// Returns the current AGC gain in dB.
    pub fn process(&mut self, block: &mut Block) -> f32 {
        let mut energy = 0.0f32;
        for &s in block.iter() {
            let k = self.k[0].process(s);
            let k = self.k[1].process(k);
            energy += k * k;
        }
        let lufs = -0.691 + 10.0 * (energy / BLOCK_SIZE as f32).max(1e-12).log10();

        let speaking = lufs > -50.0 && self.speech_lufs.is_none_or(|e| lufs > e - 20.0);
        let before = self.gain_db;
        if !self.p.enabled {
            self.gain_db = 0.0; // ramped below, like any other change
        } else if speaking {
            self.relearn = Relearn::default();
            let fast = self.speech_blocks < AGC_FAST_START_BLOCKS;
            self.speech_blocks = self.speech_blocks.saturating_add(1);
            let (window_s, slew) = if fast {
                (AGC_FAST_WINDOW_S, AGC_FAST_SLEW_DB_PER_BLOCK)
            } else {
                (AGC_SETTLED_WINDOW_S, AGC_SLEW_DB_PER_BLOCK)
            };
            // Running average in the energy domain over `window_s`.
            let estimate = match self.speech_lufs {
                None => lufs,
                Some(e) => {
                    let a = 1.0 - (-(BLOCK_SIZE as f32 / FS) / window_s).exp();
                    let mix = (1.0 - a) * 10f32.powf(e / 10.0) + a * 10f32.powf(lufs / 10.0);
                    10.0 * mix.log10()
                }
            };
            self.speech_lufs = Some(estimate);
            let want = (self.p.target_lufs - estimate).clamp(-self.p.max_cut_db, self.p.max_gain_db);
            self.gain_db += (want - self.gain_db).clamp(-slew, slew);
        } else {
            let voice = self.relearn.ignored(lufs, lufs > -50.0);
            let bump = self.speech_blocks < AGC_UNSURE_BLOCKS && self.relearn.sound >= AGC_UNSURE_IGNORED;
            if voice.is_some() || bump {
                self.speech_lufs = Some(self.relearn.level_db);
                // Settle fast from here, also back up if this was someone else after all.
                self.speech_blocks = self.speech_blocks.min(AGC_UNSURE_BLOCKS);
                self.relearn = Relearn::default();
            }
        }
        // Ramp across the block so a gain step never clicks.
        let step = (self.gain_db - before) / BLOCK_SIZE as f32;
        for (i, s) in block.iter_mut().enumerate() {
            *s *= db_to_gain(before + step * (i + 1) as f32);
        }
        self.gain_db
    }
}

// ---------- stage 14: true-peak limiter ----------

/// Lookahead in samples (1.33 ms).
const LOOKAHEAD: usize = 64;
/// The interpolated peaks lag the newest sample by this many samples.
const TP_DELAY: usize = 4;
/// Audio delay through the limiter.
pub(crate) const LIMITER_DELAY: usize = LOOKAHEAD + TP_DELAY;
const MIN_WINDOW: usize = LOOKAHEAD + 2;
const RING: usize = 128;
const TAPS: usize = 8;

pub(crate) struct Limiter {
    enabled: bool,
    ceiling: f32,
    release: f32,
    /// 4x oversampling interpolators for the three in-between phases.
    phases: [[f32; TAPS]; 3],
    history: [f32; TAPS],
    delay: [f32; RING],
    required: [f32; RING],
    held: [f32; RING],
    held_sum: f64,
    pos: usize,
    gain: f32,
}

impl Limiter {
    pub fn new() -> Self {
        // Hann-windowed sinc interpolation at fractions 1/4, 2/4, 3/4 between taps 3 and 4.
        let mut phases = [[0.0f32; TAPS]; 3];
        for (p, phase) in phases.iter_mut().enumerate() {
            let frac = (p + 1) as f32 / 4.0;
            for (k, c) in phase.iter_mut().enumerate() {
                let u = k as f32 - (TAPS / 2) as f32 + frac;
                let sinc = if u.abs() < 1e-6 { 1.0 } else { (std::f32::consts::PI * u).sin() / (std::f32::consts::PI * u) };
                let window = 0.5 * (1.0 + (std::f32::consts::PI * u / (TAPS as f32 / 2.0 + 0.5)).cos());
                *c = sinc * window;
            }
            let sum: f32 = phase.iter().sum();
            phase.iter_mut().for_each(|c| *c /= sum);
        }
        Self {
            enabled: true,
            ceiling: db_to_gain(-1.0),
            release: time_coef(60.0),
            phases,
            history: [0.0; TAPS],
            delay: [0.0; RING],
            required: [1.0; RING],
            held: [1.0; RING],
            held_sum: LOOKAHEAD as f64,
            pos: 0,
            gain: 1.0,
        }
    }

    pub fn configure(&mut self, p: &params::Limiter) {
        self.enabled = p.enabled;
        self.ceiling = db_to_gain(p.ceiling_dbtp);
        self.release = time_coef(p.release_ms);
    }

    /// Peak of the reconstructed waveform between `history[TP_DELAY]` and the sample after it
    /// (`history[k]` is the sample k steps back; tap k of each phase weights `history[k]`).
    fn true_peak(&self) -> f32 {
        let mut peak = self.history[TP_DELAY].abs();
        for phase in &self.phases {
            let v: f32 = phase.iter().zip(self.history.iter()).map(|(c, x)| c * x).sum();
            peak = peak.max(v.abs());
        }
        peak
    }

    /// Returns the largest reduction in this block (dB, >= 0).
    pub fn process(&mut self, block: &mut Block) -> f32 {
        let mut most = 0.0f32;
        for s in block.iter_mut() {
            self.history.copy_within(0..TAPS - 1, 1);
            self.history[0] = *s;
            let peak = self.true_peak();
            let need = if self.enabled && peak > self.ceiling { self.ceiling / peak } else { 1.0 };

            let at = |back: usize, pos: usize| (pos + RING - back) % RING;
            self.required[self.pos] = need;
            // Hold the smallest requirement over the window, then average over the lookahead:
            // the gain reaches the peak's requirement exactly when the peak comes out.
            let held = (0..MIN_WINDOW).map(|b| self.required[at(b, self.pos)]).fold(1.0f32, f32::min);
            self.held_sum += held as f64 - self.held[at(LOOKAHEAD, self.pos)] as f64;
            self.held[self.pos] = held;
            let smooth = (self.held_sum / LOOKAHEAD as f64) as f32;

            self.gain = if smooth < self.gain { smooth } else { smooth + self.release * (self.gain - smooth) };

            self.delay[self.pos] = *s;
            let out = self.delay[at(LIMITER_DELAY, self.pos)] * self.gain;
            *s = if self.enabled { out.clamp(-self.ceiling, self.ceiling) } else { out };
            most = most.max(-gain_to_db(self.gain));
            self.pos = (self.pos + 1) % RING;
        }
        most
    }
}

// ---------- output loudness meter ----------

/// Short-term loudness (3 s window, ungated) of the final output.
pub(crate) struct LoudnessMeter {
    k: [Biquad; 2],
    blocks: [f32; 300],
    sum: f64,
    pos: usize,
}

impl LoudnessMeter {
    pub fn new() -> Self {
        Self { k: Biquad::k_weighting(), blocks: [0.0; 300], sum: 0.0, pos: 0 }
    }
    pub fn process(&mut self, block: &Block) -> f32 {
        let mut energy = 0.0f32;
        for &s in block.iter() {
            let k = self.k[0].process(s);
            let k = self.k[1].process(k);
            energy += k * k;
        }
        let ms = energy / BLOCK_SIZE as f32;
        self.sum += ms as f64 - self.blocks[self.pos] as f64;
        self.blocks[self.pos] = ms;
        self.pos = (self.pos + 1) % self.blocks.len();
        let mean = (self.sum / self.blocks.len() as f64).max(1e-12);
        (-0.691 + 10.0 * mean.log10()) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    /// `blocks` blocks of a sine at `hz` and peak `amp`, starting at sample `start`.
    fn sine(hz: f32, amp: f32, start: usize) -> Block {
        let mut b = [0.0; BLOCK_SIZE];
        for (i, s) in b.iter_mut().enumerate() {
            *s = amp * (2.0 * PI * hz * (start + i) as f32 / FS).sin();
        }
        b
    }

    fn peak(b: &Block) -> f32 {
        b.iter().fold(0.0f32, |m, s| m.max(s.abs()))
    }

    fn rms_db(b: &Block) -> f32 {
        10.0 * (b.iter().map(|s| s * s).sum::<f32>() / BLOCK_SIZE as f32).max(1e-12).log10()
    }

    /// Run `n` blocks of a sine through `f` and return the last output block.
    fn run(n: usize, hz: f32, amp: f32, mut f: impl FnMut(&mut Block)) -> Block {
        let mut b = [0.0; BLOCK_SIZE];
        for i in 0..n {
            b = sine(hz, amp, i * BLOCK_SIZE);
            f(&mut b);
        }
        b
    }

    #[test]
    fn highpass_cuts_rumble_keeps_voice() {
        let mut hp = Highpass::new();
        hp.configure(&params::Highpass { enabled: true, hz: 80.0 });
        assert!(peak(&run(50, 20.0, 0.5, |b| hp.process(b))) < 0.5 * 0.02);
        let mut hp = Highpass::new();
        hp.configure(&params::Highpass { enabled: true, hz: 80.0 });
        assert!((peak(&run(50, 1000.0, 0.5, |b| hp.process(b))) - 0.5).abs() < 0.01);
    }

    #[test]
    fn hum_notches_remove_mains_and_harmonics() {
        let mut hum = HumNotches::new();
        hum.configure(&params::Hum { enabled: true, mains_hz: 60.0, harmonics: 4 });
        for hz in [60.0, 180.0] {
            assert!(peak(&run(200, hz, 0.5, |b| hum.process(b))) < 0.5 * 0.05, "{hz} Hz");
        }
        assert!((peak(&run(100, 1000.0, 0.5, |b| hum.process(b))) - 0.5).abs() < 0.01);
    }

    #[test]
    fn expander_turns_down_quiet_and_leaves_speech() {
        let mut e = Expander::new();
        e.configure(&params::Expander { enabled: true, threshold_db: -50.0, ratio: 2.0, range_db: 10.0, release_ms: 100.0 });
        let quiet = run(100, 300.0, 0.001, |b| {
            e.process(b);
        }); // -60 dBFS: 10 dB under threshold -> clamp at 10 dB down
        assert!((gain_to_db(peak(&quiet) / 0.001) + 10.0).abs() < 1.0);
        let loud = run(30, 300.0, 0.1, |b| {
            e.process(b);
        });
        assert!((peak(&loud) - 0.1).abs() < 0.002);
    }

    #[test]
    fn plosive_tamer_cuts_sudden_lows_only() {
        let cfg = params::Plosive { enabled: true, threshold_db: -22.0, max_reduction_db: 9.0, cutoff_hz: 150.0 };
        let mut p = Plosive::new();
        p.configure(&cfg);
        // A pop: loud lows out of nowhere, 20 ms in.
        let pop = run(2, 50.0, 0.5, |b| {
            p.process(b);
        });
        assert!(peak(&pop) < 0.5 * 0.6, "pop reduced: {}", peak(&pop));
        // A steady loud low voice is left alone once its level is established.
        let mut p = Plosive::new();
        p.configure(&cfg);
        let steady = run(200, 120.0, 0.4, |b| {
            p.process(b);
        });
        assert!(gain_to_db(peak(&steady) / 0.4).abs() < 0.5, "steady lows kept");
        let mut p = Plosive::new();
        p.configure(&cfg);
        let mut p = Plosive::new();
        p.configure(&params::Plosive { enabled: true, threshold_db: -22.0, max_reduction_db: 9.0, cutoff_hz: 150.0 });
        let voice = run(10, 2000.0, 0.5, |b| {
            p.process(b);
        });
        assert!((peak(&voice) - 0.5).abs() < 0.02, "voice untouched");
    }

    #[test]
    fn deesser_cuts_loud_sibilance_only() {
        let mut d = Deesser::new();
        d.configure(&params::Deesser { enabled: true, threshold_db: -32.0, max_reduction_db: 6.0, freq_hz: 5500.0 });
        let ess = run(20, 10_000.0, 0.3, |b| {
            d.process(b);
        });
        assert!(gain_to_db(peak(&ess) / 0.3) < -4.0, "{}", gain_to_db(peak(&ess) / 0.3));
        let vowel = run(20, 500.0, 0.3, |b| {
            d.process(b);
        });
        assert!((peak(&vowel) - 0.3).abs() < 0.01);
    }

    #[test]
    fn split_bands_keep_level_when_idle() {
        // The crossover shifts phase but must not change level anywhere, crossover included.
        for hz in [100.0, 1000.0, 5500.0, 9000.0] {
            let mut d = Deesser::new();
            d.configure(&params::Deesser { enabled: true, threshold_db: 0.0, max_reduction_db: 6.0, freq_hz: 5500.0 });
            let out = run(50, hz, 0.1, |b| {
                d.process(b);
            });
            assert!((gain_to_db(peak(&out) / 0.1)).abs() < 0.1, "{hz} Hz: {}", gain_to_db(peak(&out) / 0.1));
        }
    }

    #[test]
    fn compressor_follows_its_ratio() {
        let mut c = Compressor::new();
        let p = params::Compressor { threshold_db: -20.0, ratio: 4.0, knee_db: 0.0, makeup_db: 0.0, ..Default::default() };
        c.configure(&p);
        // Sine RMS = peak - 3 dB. Peak 0.707 -> RMS -6 dBFS: 14 dB over -> out 3.5 over -> -10.5 dB gain.
        let out = run(100, 1000.0, 0.707, |b| {
            c.process(b);
        });
        assert!((gain_to_db(peak(&out) / 0.707) + 10.5).abs() < 0.7, "{}", gain_to_db(peak(&out) / 0.707));
    }

    #[test]
    fn eq_and_tone_banks_apply_gain() {
        let mut eq = EqBank::<5>::new();
        configure_eq(&mut eq, &params::Eq { enabled: true, boom_db: 0.0, mud_db: 0.0, box_db: 0.0, harsh_db: 6.0, air_db: 0.0 });
        let out = run(50, 3500.0, 0.1, |b| eq.process(b));
        assert!((gain_to_db(peak(&out) / 0.1) - 6.0).abs() < 0.2);
        let mut eq = EqBank::<5>::new();
        configure_eq(&mut eq, &params::Eq { enabled: false, harsh_db: 6.0, ..Default::default() });
        assert!((peak(&run(50, 3500.0, 0.1, |b| eq.process(b))) - 0.1).abs() < 1e-4);
    }

    #[test]
    fn breath_control_dips_quiet_noise_between_words() {
        let mut br = Breath::new();
        br.configure(&params::Breath { enabled: true, reduction_db: 6.0 });
        // Establish speech around -20 dB with a voiced tone.
        for i in 0..100 {
            let mut b = sine(200.0, 0.14, i * BLOCK_SIZE);
            assert!(!br.process(&mut b));
        }
        // Then a breath: quiet white noise at about -45 dB.
        let mut seed = 99u32;
        let mut last = [0.0; BLOCK_SIZE];
        let mut flagged = false;
        for _ in 0..30 {
            for s in last.iter_mut() {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *s = (seed as f32 / u32::MAX as f32 - 0.5) * 0.02;
            }
            let before = rms_db(&last);
            flagged |= br.process(&mut last);
            assert!(rms_db(&last) <= before + 0.01);
        }
        assert!(flagged);
    }

    fn agc() -> Agc {
        let mut agc = Agc::new();
        agc.configure(&params::Agc { enabled: true, target_lufs: -16.0, max_gain_db: 9.0, max_cut_db: 6.0 });
        agc
    }

    /// Feed `blocks` blocks of a 1 kHz sine at peak `amp`, continuing from `start`; return the gain.
    fn feed(agc: &mut Agc, amp: f32, start: usize, blocks: usize) -> f32 {
        let mut gain = 0.0;
        for i in start..start + blocks {
            let mut b = sine(1000.0, amp, i * BLOCK_SIZE);
            gain = agc.process(&mut b);
        }
        gain
    }

    #[test]
    fn agc_fast_start_settles_within_a_second() {
        // 1 kHz sine, K-weight ~0 dB: peak 0.1 -> about -23 LUFS, 7 dB under target.
        let mut a = agc();
        let gain = feed(&mut a, 0.1, 0, 100);
        assert!((gain - 7.0).abs() < 0.7, "after 1 s of speech the AGC is at {gain} dB, want ~+7");
    }

    #[test]
    fn agc_is_gentle_once_settled_and_holds_in_silence() {
        let mut a = agc();
        let settled = feed(&mut a, 0.1, 0, 400);
        assert!((settled - 7.0).abs() < 0.5, "settled at {settled}");
        // Speaking 6 dB louder: the settled AGC (3 s window, 6 dB/s) only drifts part of the way
        // in 1 s, where the fast start would have made most of the move.
        let after = feed(&mut a, 0.2, 400, 100);
        assert!(settled - after > 0.5 && settled - after < 3.0, "moved {} dB in 1 s", settled - after);
        let held = after;
        let mut gain = 0.0;
        for _ in 0..100 {
            gain = a.process(&mut [0.0; BLOCK_SIZE]);
        }
        assert_eq!(gain, held, "silence does not move the AGC");
    }

    #[test]
    fn limiter_keeps_true_peaks_under_the_ceiling() {
        let mut lim = Limiter::new();
        lim.configure(&params::Limiter { enabled: true, ceiling_dbtp: -1.0, release_ms: 60.0 });
        let ceiling = db_to_gain(-1.0);
        // Near fs/4 with a phase offset, sample peaks understate the true peak.
        let mut b = [0.0; BLOCK_SIZE];
        let mut worst = 0.0f32;
        let mut history = [0.0f32; 4096];
        let mut n = 0;
        for blk in 0..40 {
            for (i, s) in b.iter_mut().enumerate() {
                let t = (blk * BLOCK_SIZE + i) as f32;
                *s = 1.4 * (2.0 * PI * 11_000.0 * t / FS + 0.7).sin();
            }
            lim.process(&mut b);
            if blk >= 4 {
                for &s in b.iter() {
                    worst = worst.max(s.abs());
                    if n < history.len() {
                        history[n] = s;
                    }
                    n += 1;
                }
            }
        }
        assert!(worst <= ceiling + 1e-6);
        // Interpolate the output 8x to check its true peak too.
        let mut tp = 0.0f32;
        for i in 8..history.len() - 8 {
            for f in 0..8 {
                let frac = f as f32 / 8.0;
                let mut v = 0.0;
                for k in -7i32..=8 {
                    let u = k as f32 - frac;
                    let sinc = if u.abs() < 1e-6 { 1.0 } else { (PI * u).sin() / (PI * u) };
                    v += history[(i as i32 + k) as usize] * sinc * (0.5 + 0.5 * (PI * u / 8.5).cos());
                }
                tp = tp.max(v.abs());
            }
        }
        assert!(gain_to_db(tp) < -0.5, "true peak {:.2} dBTP", gain_to_db(tp));
    }

    #[test]
    fn limiter_is_a_pure_delay_below_the_ceiling() {
        let mut lim = Limiter::new();
        let mut input = Vec::new();
        let mut output = Vec::new();
        for blk in 0..3 {
            let mut b = sine(440.0, 0.5, blk * BLOCK_SIZE);
            input.extend_from_slice(&b);
            lim.process(&mut b);
            output.extend_from_slice(&b);
        }
        for i in LIMITER_DELAY..output.len() {
            assert!((output[i] - input[i - LIMITER_DELAY]).abs() < 1e-6);
        }
    }

    #[test]
    fn loudness_meter_reads_a_known_tone() {
        let mut m = LoudnessMeter::new();
        let mut lufs = 0.0;
        for i in 0..300 {
            lufs = m.process(&sine(1000.0, 0.1, i * BLOCK_SIZE));
        }
        // 1 kHz sine at -20 dBFS peak = -23 dBFS RMS; K-weighting adds ~+0.7 dB at 1 kHz; -0.691 offset.
        assert!((lufs + 23.0).abs() < 1.0, "{lufs}");
    }

    #[test]
    fn plosive_tamer_leaves_a_deep_voice_alone_when_it_starts_talking() {
        for f0 in [90.0f32, 110.0] {
            let mut p = Plosive::new();
            p.configure(&params::Plosive::default());
            for _ in 0..100 {
                p.process(&mut [0.0; BLOCK_SIZE]);
            }
            let mut most = 0.0f32;
            for i in 0..50 {
                let mut b = [0.0; BLOCK_SIZE];
                for (j, s) in b.iter_mut().enumerate() {
                    let t = (i * BLOCK_SIZE + j) as f32 / FS;
                    let fade_in = (t / 0.02).min(1.0);
                    let voice: f32 = (1..25).map(|k| (2.0 * PI * f0 * k as f32 * t + (k * k) as f32).sin() / k as f32).sum();
                    *s = 0.12 * fade_in * voice;
                }
                most = most.max(p.process(&mut b));
            }
            assert!(most < 1.0, "{f0} Hz voice lost {most:.1} dB of its lows at the start of a word");
        }
    }

    /// Words and pauses: 0.3 s of a tone at peak `amp`, 0.1 s of silence, for `blocks` blocks.
    fn talk(agc: &mut Agc, amp: f32, blocks: usize) -> f32 {
        (0..blocks).map(|i| agc.process(&mut sine(1000.0, if i % 40 < 30 { amp } else { 0.0 }, i * BLOCK_SIZE))).last().unwrap()
    }

    #[test]
    fn agc_is_not_frozen_by_a_bump_before_the_first_word() {
        let mut a = agc();
        a.process(&mut sine(1000.0, 0.7, 0)); // 10 ms: something knocked the mic
        let gain = talk(&mut a, 0.03, 500); // then a quiet voice, ~17 dB under the target
        assert!(gain > 8.0, "5 s of talking later the AGC gives {gain:.1} dB, want the full +9");
    }

    #[test]
    fn agc_follows_a_mic_that_was_turned_down() {
        let mut a = agc();
        assert!(talk(&mut a, 0.5, 600) < -3.0, "loud mic: turned down");
        let gain = talk(&mut a, 0.03, 1500);
        assert!(gain > 5.0, "15 s after the mic got 24 dB quieter the AGC is at {gain:.1} dB");
    }

    #[test]
    fn agc_does_not_pump_up_steady_noise_in_a_long_pause() {
        let mut a = agc();
        let before = talk(&mut a, 0.5, 600);
        let after = feed(&mut a, 0.02, 0, 3000); // 30 s of steady hum, 28 dB under the voice
        assert_eq!(after, before);
    }

    #[test]
    fn breath_control_does_not_dip_the_voice_after_the_mic_was_turned_down() {
        let mut br = Breath::new();
        br.configure(&params::Breath { enabled: true, reduction_db: 6.0 });
        for i in 0..200 {
            br.process(&mut sine(200.0, 0.5, i * BLOCK_SIZE));
        }
        for i in 0..1500 {
            br.process(&mut sine(200.0, if i % 40 < 30 { 0.04 } else { 0.0 }, i * BLOCK_SIZE));
        }
        // An "s" 6 dB under the voice is part of a word, not a breath.
        let mut seed = 7u32;
        let mut dipped = 0;
        for _ in 0..10 {
            let mut b = [0.0; BLOCK_SIZE];
            for s in b.iter_mut() {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *s = (seed as f32 / u32::MAX as f32 - 0.5) * 0.05;
            }
            dipped += br.process(&mut b) as u32;
        }
        assert_eq!(dipped, 0, "s sounds treated as breaths");
    }
}
