//! The chain in two halves around the AI:
//!   PreChain  (mic thread, before the AI):    1 input gain
//!   PostChain (output thread, after the AI):  2 high-pass + hum notches, 7 expander, 8 plosives,
//!             9 EQ, 10 de-esser, 11 compressor + warmth/presence, 12 breaths, 13 AGC,
//!             14 true-peak limiter
//! Stage 3 (AI) runs on its own thread; 4–6 come in later steps.
//!
//! Why the high-pass is after the AI (the spec first put it before): `cast bench` on a real
//! Fantech clip, DNSMOS at equal loudness, DFN3: an 80 Hz high-pass on its own cost 0.03 OVRL,
//! but placed in front of DeepFilterNet it cost 0.19 (cutoffs down to 40 Hz still cost 0.07).
//! The model was trained on unfiltered audio and does worse without the low bands.
//! Input gain stays in front: more level into DFN scored better (+0.11 OVRL for +12 dB).
//!
//! New settings arrive through a lock-free slot that always holds the newest ones and are picked up
//! at the next block, so knob changes never allocate or lock on the audio threads.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering::AcqRel, Ordering::Relaxed};
use std::sync::Arc;

use super::params::ChainParams;
use super::sanitize;
use super::stages::*;
use crate::{Processor, Stats, BLOCK_SIZE, SAMPLE_RATE};

/// Delay the chain adds (the limiter's lookahead), in ms.
pub const CHAIN_LATENCY_MS: f32 = LIMITER_DELAY as f32 * 1000.0 / SAMPLE_RATE as f32;

// ---------- newest settings, from one thread to another ----------

/// Triple buffer: the writer fills its own slot and swaps it with the middle one, the reader swaps
/// its slot with the middle one when that is new. Neither ever waits, and unlike a queue it can't
/// fill up while the audio stands still (mic unplugged) and lose the newest settings.
struct Slots {
    cells: [UnsafeCell<ChainParams>; 3],
    /// Index of the middle slot, plus `FRESH` when the reader hasn't taken it yet.
    middle: AtomicUsize,
}

const FRESH: usize = 4;
const INDEX: usize = 3;

// SAFETY: the writer, the reader and `middle` each hold a different slot index at all times (every
// hand-over is an atomic swap), so a slot is only ever touched by the one side holding it.
unsafe impl Sync for Slots {}

struct SettingsWriter {
    slots: Arc<Slots>,
    mine: usize,
}

struct SettingsReader {
    slots: Arc<Slots>,
    mine: usize,
}

fn settings_link(p: ChainParams) -> (SettingsWriter, SettingsReader) {
    let slots = Arc::new(Slots { cells: [UnsafeCell::new(p), UnsafeCell::new(p), UnsafeCell::new(p)], middle: AtomicUsize::new(1) });
    (SettingsWriter { slots: slots.clone(), mine: 0 }, SettingsReader { slots, mine: 2 })
}

impl SettingsWriter {
    fn send(&mut self, p: ChainParams) {
        // SAFETY: `mine` belongs to the writer until the swap below (see `Slots`).
        unsafe { *self.slots.cells[self.mine].get() = p };
        self.mine = self.slots.middle.swap(self.mine | FRESH, AcqRel) & INDEX;
    }
}

impl SettingsReader {
    /// The newest settings, if there are any since the last call.
    fn latest(&mut self) -> Option<ChainParams> {
        if self.slots.middle.load(Relaxed) & FRESH == 0 {
            return None;
        }
        self.mine = self.slots.middle.swap(self.mine, AcqRel) & INDEX;
        // SAFETY: `mine` belongs to the reader until its next swap (see `Slots`).
        Some(unsafe { *self.slots.cells[self.mine].get() })
    }
}

/// Control side: publishes settings to both halves.
pub struct ChainControl {
    pre: SettingsWriter,
    post: SettingsWriter,
}

impl ChainControl {
    /// Send new settings (raw knob values; Intensity is applied here). They replace any the audio
    /// side has not picked up yet.
    pub fn publish(&mut self, params: &ChainParams) {
        let effective = params.effective();
        self.pre.send(effective);
        self.post.send(effective);
    }
}

/// Build both halves configured with `params`, plus the control handle.
pub fn build(params: &ChainParams, stats: Arc<Stats>) -> (PreChain, PostChain, ChainControl) {
    let effective = params.effective();
    let (pre_tx, pre_rx) = settings_link(effective);
    let (post_tx, post_rx) = settings_link(effective);
    let mut pre = PreChain::new(pre_rx);
    pre.configure(&effective);
    let mut post = PostChain::new(post_rx, stats);
    post.configure(&effective);
    (pre, post, ChainControl { pre: pre_tx, post: post_tx })
}

pub struct PreChain {
    rx: SettingsReader,
    gain: InputGain,
}

impl PreChain {
    fn new(rx: SettingsReader) -> Self {
        Self { rx, gain: InputGain::new() }
    }

    fn configure(&mut self, p: &ChainParams) {
        self.gain.configure(p);
    }

    /// Settings may have changed while no mic was running: apply the current ones before the first block,
    /// so it does not start on the old ones.
    pub fn resync(&mut self, params: &ChainParams) {
        let _ = self.rx.latest(); // so older settings cannot be applied after these
        self.configure(&params.effective());
    }
}

impl Processor for PreChain {
    fn process(&mut self, block: &mut [f32; BLOCK_SIZE]) {
        if let Some(p) = self.rx.latest() {
            self.configure(&p);
        }
        sanitize(block);
        self.gain.process(block);
    }
}

pub struct PostChain {
    rx: SettingsReader,
    stats: Arc<Stats>,
    highpass: Faded<Highpass>,
    hum: Faded<HumNotches>,
    expander: Expander,
    plosive: Faded<Plosive>,
    eq: Faded<EqBank<5>>,
    deesser: Faded<Deesser>,
    compressor: Compressor,
    tone: Faded<EqBank<2>>,
    breath: Breath,
    agc: Agc,
    limiter: Limiter,
    meter: LoudnessMeter,
}

impl PostChain {
    fn new(rx: SettingsReader, stats: Arc<Stats>) -> Self {
        Self {
            rx,
            stats,
            highpass: Faded::new(Highpass::new()),
            hum: Faded::new(HumNotches::new()),
            expander: Expander::new(),
            plosive: Faded::new(Plosive::new()),
            eq: Faded::new(EqBank::new()),
            deesser: Faded::new(Deesser::new()),
            compressor: Compressor::new(),
            tone: Faded::new(EqBank::new()),
            breath: Breath::new(),
            agc: Agc::new(),
            limiter: Limiter::new(),
            meter: LoudnessMeter::new(),
        }
    }

    fn configure(&mut self, p: &ChainParams) {
        let makeup = if p.compressor.enabled { p.compressor.makeup_db } else { 0.0 };
        self.stats.fixed_gain_db.store(p.input_gain_db + makeup);
        self.highpass.configure(|s| s.configure(&p.highpass));
        self.hum.configure(|s| s.configure(&p.hum));
        self.expander.configure(&p.expander);
        self.plosive.configure(|s| s.configure(&p.plosive));
        self.eq.configure(|s| configure_eq(s, &p.eq));
        self.deesser.configure(|s| s.configure(&p.deesser));
        self.compressor.configure(&p.compressor);
        self.tone.configure(|s| configure_tone(s, &p.tone));
        self.breath.configure(&p.breath);
        self.agc.configure(&p.agc);
        self.limiter.configure(&p.limiter);
    }
}

impl Processor for PostChain {
    fn process(&mut self, block: &mut [f32; BLOCK_SIZE]) {
        if let Some(p) = self.rx.latest() {
            self.configure(&p);
        }
        sanitize(block);
        self.highpass.process(block);
        self.hum.process(block);
        let s = &self.stats;
        s.expander_gr.fetch_max(self.expander.process(block));
        s.plosive_gr.fetch_max(self.plosive.process(block));
        self.eq.process(block);
        s.deesser_gr.fetch_max(self.deesser.process(block));
        s.compressor_gr.fetch_max(self.compressor.process(block));
        self.tone.process(block);
        if self.breath.process(block) {
            s.breaths.fetch_add(1, Relaxed);
        }
        s.agc_gain_db.store(self.agc.process(block));
        s.limiter_gr.fetch_max(self.limiter.process(block));
        s.lufs.store(self.meter.process(block));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::gain_to_db;
    use std::f32::consts::PI;

    fn voice_like(i: usize, amp: f32) -> [f32; BLOCK_SIZE] {
        // A few harmonics of 150 Hz, like a sustained vowel.
        let mut b = [0.0; BLOCK_SIZE];
        for (j, s) in b.iter_mut().enumerate() {
            let t = (i * BLOCK_SIZE + j) as f32 / crate::SAMPLE_RATE as f32;
            *s = amp * [1.0, 0.5, 0.3, 0.2].iter().enumerate().map(|(h, a)| a * (2.0 * PI * 150.0 * (h + 1) as f32 * t).sin()).sum::<f32>() / 2.0;
        }
        b
    }

    #[test]
    fn off_preset_is_transparent_apart_from_the_limiter_delay() {
        let stats = Arc::new(Stats::default());
        let (mut pre, mut post, _) = build(&ChainParams::preset("off").unwrap(), stats);
        let mut input = Vec::new();
        let mut output = Vec::new();
        for i in 0..5 {
            let mut b = voice_like(i, 0.5);
            input.extend_from_slice(&b);
            pre.process(&mut b);
            post.process(&mut b);
            output.extend_from_slice(&b);
        }
        for i in LIMITER_DELAY..output.len() {
            assert!((output[i] - input[i - LIMITER_DELAY]).abs() < 1e-5, "sample {i}");
        }
    }

    #[test]
    fn podcast_preset_levels_quiet_and_loud_voices_toward_the_target() {
        let mut finals = Vec::new();
        // Voices about -28 and -16 LUFS in (12 dB apart).
        for amp in [0.1f32, 0.4] {
            let stats = Arc::new(Stats::default());
            let (mut pre, mut post, _) = build(&ChainParams::default(), stats.clone());
            for i in 0..1000 {
                let mut b = voice_like(i, amp);
                pre.process(&mut b);
                post.process(&mut b);
                assert!(b.iter().all(|s| s.is_finite() && s.abs() <= 0.9));
            }
            finals.push(stats.lufs.load());
        }
        let spread_in = gain_to_db(0.4 / 0.1);
        let spread_out = (finals[1] - finals[0]).abs();
        assert!(spread_out < spread_in / 2.0, "12 dB apart in, {spread_out:.1} dB apart out ({finals:?})");
        assert!(finals.iter().all(|l| (*l + 16.0).abs() < 4.0), "near -16 LUFS: {finals:?}");
    }

    #[test]
    fn settings_changes_reach_both_halves() {
        let stats = Arc::new(Stats::default());
        let (mut pre, mut post, mut control) = build(&ChainParams::preset("off").unwrap(), stats);
        let mut p = ChainParams::preset("off").unwrap();
        p.input_gain_db = -6.0;
        control.publish(&p);
        let mut last = 0.0;
        for i in 0..20 {
            let mut b = voice_like(i, 0.5);
            let before = b.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            pre.process(&mut b);
            post.process(&mut b);
            last = gain_to_db(b.iter().fold(0.0f32, |m, s| m.max(s.abs())) / before);
        }
        assert!((last + 6.0).abs() < 0.3, "{last}");
    }

    fn off() -> ChainParams {
        ChainParams::preset("off").unwrap()
    }

    #[test]
    fn one_broken_sample_does_not_silence_cast_for_good() {
        // A driver or a model can hand over a NaN or a huge value. Filters keep their state, so
        // one of those used to stay in there and turn every later sample into NaN.
        for bad in [f32::NAN, f32::INFINITY, -f32::INFINITY, 1e30] {
            for at_ai_output in [false, true] {
                let stats = Arc::new(Stats::default());
                let mut p = ChainParams::default();
                p.highpass.enabled = true;
                p.hum.enabled = true;
                let (mut pre, mut post, _) = build(&p, stats.clone());
                let mut last = [0.0; BLOCK_SIZE];
                for i in 0..400 {
                    let mut b = voice_like(i, 0.2);
                    if i == 50 && !at_ai_output {
                        b[7] = bad;
                    }
                    pre.process(&mut b);
                    assert!(b.iter().all(|s| s.is_finite()), "the AI must not get {bad} either");
                    if i == 50 && at_ai_output {
                        b[7] = bad;
                    }
                    post.process(&mut b);
                    assert!(b.iter().all(|s| s.is_finite()), "{bad} came out at block {i}");
                    last = b;
                }
                let peak = last.iter().fold(0.0f32, |m, s| m.max(s.abs()));
                assert!(peak > 0.1, "{bad}: the voice is back, peak {peak}");
                assert!(stats.lufs.load().is_finite());
            }
        }
    }

    #[test]
    fn the_newest_settings_arrive_even_when_nobody_was_listening() {
        // The audio side stands still (mic unplugged) while the user moves a slider.
        let (mut pre, mut post, mut control) = build(&off(), Arc::new(Stats::default()));
        let mut p = off();
        for db in 0..=20 {
            p.input_gain_db = -db as f32;
            control.publish(&p);
        }
        let mut gain = 0.0;
        for i in 0..20 {
            let mut b = voice_like(i, 0.5);
            let before = b.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            pre.process(&mut b);
            post.process(&mut b);
            gain = gain_to_db(b.iter().fold(0.0f32, |m, s| m.max(s.abs())) / before);
        }
        assert!((gain + 20.0).abs() < 0.3, "the last slider position was -20 dB, got {gain:.1}");
    }

    /// Loudest thing above ~8 kHz while the settings change from `a` to `b` during a steady
    /// 1 kHz + 200 Hz tone, dBFS. The tone has nothing up there, so what is there is the click.
    fn click_db(a: &ChainParams, b: &ChainParams, amp: f32) -> f32 {
        use crate::dsp::Biquad;
        let (mut pre, mut post, mut control) = build(a, Arc::new(Stats::default()));
        let mut hp = [Biquad::highpass(8000.0, 0.7); 4];
        let mut worst = 0.0f32;
        for i in 0..400 {
            if i == 300 {
                control.publish(b);
            }
            let mut block = [0.0f32; BLOCK_SIZE];
            for (j, s) in block.iter_mut().enumerate() {
                // f64: the rounding of an f32 clock is itself noise at the level checked here.
                let w = 2.0 * std::f64::consts::PI * (i * BLOCK_SIZE + j) as f64 / f64::from(crate::SAMPLE_RATE);
                *s = amp * ((1000.0 * w + 0.6).sin() + (200.0 * w + 1.1).sin()) as f32;
            }
            pre.process(&mut block);
            post.process(&mut block);
            for s in block {
                let h = hp.iter_mut().fold(s, |x, f| f.process(x));
                if i >= 299 {
                    worst = worst.max(h.abs());
                }
            }
        }
        gain_to_db(worst)
    }

    #[test]
    fn live_setting_changes_do_not_click() {
        let with = |f: fn(&mut ChainParams)| {
            let mut p = off();
            f(&mut p);
            p
        };
        // (what, settings, tone level): switched on and off again.
        let cases: [(&str, ChainParams, f32); 9] = [
            ("high-pass", with(|p| p.highpass.enabled = true), 0.15),
            ("hum", with(|p| p.hum.enabled = true), 0.15),
            ("expander", with(|p| p.expander.enabled = true), 0.001),
            ("plosive", with(|p| p.plosive.enabled = true), 0.15),
            ("eq", with(|p| (p.eq.enabled, p.eq.mud_db, p.eq.air_db) = (true, -4.0, 4.0)), 0.15),
            ("de-esser", with(|p| p.deesser.enabled = true), 0.15),
            ("tone", with(|p| (p.tone.warmth_db, p.tone.presence_db) = (4.0, 4.0)), 0.15),
            ("agc", with(|p| p.agc.enabled = true), 0.03),
            ("whole preset", ChainParams::default(), 0.1),
        ];
        let mut bad = Vec::new();
        for (what, on, amp) in &cases {
            // Relative to the tone, so a quiet tone doesn't hide a click.
            let (up, down) = (click_db(&off(), on, *amp), click_db(on, &off(), *amp));
            let tone = gain_to_db(*amp);
            if up - tone > -55.0 || down - tone > -55.0 {
                bad.push(format!("{what}: on {:.0} dB, off {:.0} dB", up - tone, down - tone));
            }
        }
        assert!(bad.is_empty(), "clicks relative to the tone: {bad:#?}");
    }
}
