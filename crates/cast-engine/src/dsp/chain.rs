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
//! New settings arrive through a lock-free queue of plain `Copy` values and are picked up at
//! the next block, so knob changes never allocate or lock on the audio threads.

use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

use rtrb::{Consumer, Producer, RingBuffer};

use super::params::ChainParams;
use super::stages::*;
use crate::{Processor, Stats, BLOCK_SIZE, SAMPLE_RATE};

/// Delay the chain adds (the limiter's lookahead), in ms.
pub const CHAIN_LATENCY_MS: f32 = LIMITER_DELAY as f32 * 1000.0 / SAMPLE_RATE as f32;

/// Control side: publishes settings to both halves.
pub struct ChainControl {
    pre: Producer<ChainParams>,
    post: Producer<ChainParams>,
}

impl ChainControl {
    /// Send new settings (raw knob values; Intensity is applied here). If a half has not
    /// picked up the previous update yet, the newest one still gets through next time.
    pub fn publish(&mut self, params: &ChainParams) {
        let effective = params.effective();
        for tx in [&mut self.pre, &mut self.post] {
            // A full queue holds 8 unread updates; dropping this one only delays it until the
            // next publish, and the reader always applies the newest it finds.
            let _ = tx.push(effective);
        }
    }
}

/// Build both halves configured with `params`, plus the control handle.
pub fn build(params: &ChainParams, stats: Arc<Stats>) -> (PreChain, PostChain, ChainControl) {
    let (pre_tx, pre_rx) = RingBuffer::new(8);
    let (post_tx, post_rx) = RingBuffer::new(8);
    let effective = params.effective();
    let mut pre = PreChain::new(pre_rx);
    pre.configure(&effective);
    let mut post = PostChain::new(post_rx, stats);
    post.configure(&effective);
    (pre, post, ChainControl { pre: pre_tx, post: post_tx })
}

/// Newest settings waiting in the queue, if any.
fn latest(rx: &mut Consumer<ChainParams>) -> Option<ChainParams> {
    let mut newest = None;
    while let Ok(p) = rx.pop() {
        newest = Some(p);
    }
    newest
}

pub struct PreChain {
    rx: Consumer<ChainParams>,
    gain: InputGain,
}

impl PreChain {
    fn new(rx: Consumer<ChainParams>) -> Self {
        Self { rx, gain: InputGain::new() }
    }

    fn configure(&mut self, p: &ChainParams) {
        self.gain.configure(p);
    }
}

impl Processor for PreChain {
    fn process(&mut self, block: &mut [f32; BLOCK_SIZE]) {
        if let Some(p) = latest(&mut self.rx) {
            self.configure(&p);
        }
        self.gain.process(block);
    }
}

pub struct PostChain {
    rx: Consumer<ChainParams>,
    stats: Arc<Stats>,
    highpass: Highpass,
    hum: HumNotches,
    expander: Expander,
    plosive: Plosive,
    eq: EqBank<5>,
    deesser: Deesser,
    compressor: Compressor,
    tone: EqBank<2>,
    breath: Breath,
    agc: Agc,
    limiter: Limiter,
    meter: LoudnessMeter,
}

impl PostChain {
    fn new(rx: Consumer<ChainParams>, stats: Arc<Stats>) -> Self {
        Self {
            rx,
            stats,
            highpass: Highpass::new(),
            hum: HumNotches::new(),
            expander: Expander::new(),
            plosive: Plosive::new(),
            eq: EqBank::new(),
            deesser: Deesser::new(),
            compressor: Compressor::new(),
            tone: EqBank::new(),
            breath: Breath::new(),
            agc: Agc::new(),
            limiter: Limiter::new(),
            meter: LoudnessMeter::new(),
        }
    }

    fn configure(&mut self, p: &ChainParams) {
        self.highpass.configure(&p.highpass);
        self.hum.configure(&p.hum);
        self.expander.configure(&p.expander);
        self.plosive.configure(&p.plosive);
        configure_eq(&mut self.eq, &p.eq);
        self.deesser.configure(&p.deesser);
        self.compressor.configure(&p.compressor);
        configure_tone(&mut self.tone, &p.tone);
        self.breath.configure(&p.breath);
        self.agc.configure(&p.agc);
        self.limiter.configure(&p.limiter);
    }
}

impl Processor for PostChain {
    fn process(&mut self, block: &mut [f32; BLOCK_SIZE]) {
        if let Some(p) = latest(&mut self.rx) {
            self.configure(&p);
        }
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
}
