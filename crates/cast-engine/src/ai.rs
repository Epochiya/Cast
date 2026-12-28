//! The AI thread: takes raw 10 ms blocks, denoises them, hands them back.
//!
//! It may allocate and take its time; neither audio thread ever waits for it. The output side
//! (see `engine::OutputSource`) plays the AI's version of each block if it is ready when the block
//! is due, and the raw block if not, and asks for the RNNoise fallback when the AI keeps missing.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

use rtrb::{Consumer, Producer, RingBuffer};

use crate::denoise::{self, Denoiser, EngineKind, RnNoise};
use crate::idle::IdleGate;
use crate::voices::{self, VoiceFilter};
use crate::{Result, Stats, BLOCK_SIZE};

/// Late blocks in a row before falling back from the chosen model to RNNoise.
pub(crate) const FALLBACK_AFTER: u32 = 3;
/// Blocks queued for the AI beyond which it skips ahead: those would go out raw anyway.
const MAX_BACKLOG: usize = 4;
/// Queue depth both ways between the threads.
const QUEUE_BLOCKS: usize = 16;

/// After falling back, how long before the chosen model is tried again: 3 s, doubling up to a minute
/// each time it fails, back to 3 s once it has kept up for a minute. In 10 ms blocks.
const FIRST_WAIT: u32 = 300;
const LONGEST_WAIT: u32 = 6000;
const STEADY_AFTER: u32 = 6000;
/// The try: the model runs along unheard for this many blocks, each within the time allowed.
const TRIAL_BLOCKS: u32 = 50;
const TRIAL_LIMIT: Duration = Duration::from_millis(6);

/// Brings the chosen model back after the RNNoise fallback, once the PC has time for it again.
struct Comeback {
    wait: u32,
    left: u32,
    trial: u32,
    /// Blocks since the last fallback ended.
    steady: u32,
    fallen: bool,
}

impl Comeback {
    fn new() -> Self {
        Self { wait: FIRST_WAIT, left: 0, trial: 0, steady: STEADY_AFTER, fallen: false }
    }

    /// Per block: true when the chosen model should run along unheard, as a try.
    fn trying(&mut self, falling_back: bool) -> bool {
        if !falling_back {
            self.steady = self.steady.saturating_add(1);
            self.fallen = false;
            return false;
        }
        if !self.fallen {
            self.fallen = true;
            self.wait = if self.steady >= STEADY_AFTER { FIRST_WAIT } else { (self.wait * 2).min(LONGEST_WAIT) };
            self.left = self.wait;
            self.trial = 0;
        }
        self.left = self.left.saturating_sub(1);
        self.left == 0
    }

    /// The result of a try; true when the model is back.
    fn tried(&mut self, took: Duration, ok: bool) -> bool {
        if !ok || took > TRIAL_LIMIT {
            self.wait = (self.wait * 2).min(LONGEST_WAIT);
            self.left = self.wait;
            self.trial = 0;
            return false;
        }
        self.trial += 1;
        if self.trial < TRIAL_BLOCKS {
            return false;
        }
        self.steady = 0;
        true
    }
}

/// Ask Windows to run this thread ahead of games and other programs, as it does for audio.
fn run_as_audio() {
    #[cfg(windows)]
    {
        use windows::{core::w, Win32::System::Threading::AvSetMmThreadCharacteristicsW};
        let mut task = 0u32;
        // Lasts until the thread ends. Without it (the service is off) Cast works as before.
        let _ = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) };
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Block {
    pub seq: u64,
    pub data: [f32; BLOCK_SIZE],
}

#[derive(Default)]
pub(crate) struct AiShared {
    pub shutdown: AtomicBool,
    pub fallback: AtomicBool,
    /// Most the AI may turn noise down (f32 dB as bits), set from the chain's `denoise` knob.
    pub max_reduction_db: AtomicU32,
    /// Run other-voices suppression after the denoiser (the chain's `voices` switch).
    pub voices: AtomicBool,
    /// Smart idle on (the chain's `idle.enabled`) and after how much silence (f32 ms as bits).
    pub idle: AtomicBool,
    pub idle_after_ms: AtomicU32,
}

impl AiShared {
    fn new(db: f32, voices: bool) -> Self {
        let s = Self::default();
        s.max_reduction_db.store(db.to_bits(), Relaxed);
        s.voices.store(voices, Relaxed);
        s
    }
}

/// Owner side of the AI thread; stops and joins it on drop.
pub(crate) struct AiThread {
    handle: Option<JoinHandle<()>>,
    shared: Arc<AiShared>,
}

impl AiThread {
    pub(crate) fn set_max_reduction(&self, db: f32) {
        self.shared.max_reduction_db.store(db.to_bits(), Relaxed);
    }

    /// Switch other-voices suppression. A no-op if its model was not found at start.
    pub(crate) fn set_voices(&self, on: bool) {
        self.shared.voices.store(on, Relaxed);
    }

    /// Smart idle: skip the model after `after_ms` of silence (see `idle.rs`).
    pub(crate) fn set_idle(&self, on: bool, after_ms: f32) {
        self.shared.idle_after_ms.store(after_ms.to_bits(), Relaxed);
        self.shared.idle.store(on, Relaxed);
    }
}

impl Drop for AiThread {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Relaxed);
        if let Some(h) = self.handle.take() {
            h.thread().unpark();
            let _ = h.join();
        }
    }
}

/// Input-thread end: send raw blocks.
pub(crate) struct AiSender {
    tx: Producer<Block>,
    thread: Thread,
}

impl AiSender {
    pub(crate) fn send(&mut self, block: Block, stats: &Stats) {
        if self.tx.push(block).is_err() {
            stats.ai_skipped.fetch_add(1, Relaxed);
        }
        self.thread.unpark();
    }
}

/// Output-thread end: collect results, and switch the AI to RNNoise when asked.
pub(crate) struct AiReceiver {
    pub rx: Consumer<Block>,
    pub shared: Arc<AiShared>,
    /// False when the chosen engine already is RNNoise.
    pub can_fallback: bool,
}

/// Start the AI thread with `kind`. Models load on that thread; load errors come back here.
/// The voice model loads whenever its file is there, so `voices` can be switched on later;
/// a missing file is only an error when `voices` is on from the start.
pub(crate) fn start(
    kind: EngineKind,
    models: PathBuf,
    max_reduction_db: f32,
    voices: bool,
    stats: Arc<Stats>,
) -> Result<(AiThread, AiSender, AiReceiver)> {
    let (to_ai, ai_rx) = RingBuffer::<Block>::new(QUEUE_BLOCKS);
    let (ai_tx, from_ai) = RingBuffer::<Block>::new(QUEUE_BLOCKS);
    let shared = Arc::new(AiShared::new(max_reduction_db, voices));
    let (ready_tx, ready_rx) = mpsc::channel::<std::result::Result<(), String>>();

    let thread_shared = shared.clone();
    let handle = thread::Builder::new().name("cast-ai".into()).spawn(move || {
        let primary = match denoise::build(kind, &models) {
            Ok(d) => d,
            Err(e) => {
                let _ = ready_tx.send(Err(e.to_string()));
                return;
            }
        };
        let voice_filter = match voices::load(&models) {
            Ok(v) => Some(v),
            Err(e) if voices => {
                let _ = ready_tx.send(Err(e.to_string()));
                return;
            }
            Err(_) => None,
        };
        let fallback: Option<Box<dyn Denoiser>> =
            if can_fallback(kind) { Some(Box::new(RnNoise::new())) } else { None };
        run_as_audio();
        stats.set_engine(kind);
        let _ = ready_tx.send(Ok(()));
        let gate = IdleGate::new(kind.algorithmic_latency_ms());
        ai_loop(kind, primary, fallback, voice_filter, gate, (ai_rx, ai_tx), &thread_shared, &stats);
    })?;

    match ready_rx.recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(e.into()),
        Err(_) => return Err("AI thread exited while loading the model".into()),
    }

    let sender = AiSender { tx: to_ai, thread: handle.thread().clone() };
    let receiver = AiReceiver { rx: from_ai, shared: shared.clone(), can_fallback: can_fallback(kind) };
    Ok((AiThread { handle: Some(handle), shared }, sender, receiver))
}

/// RNNoise is the fallback for the heavier engines. With the engine off the thread only runs
/// the voice stage, and there is nothing to fall back to.
fn can_fallback(kind: EngineKind) -> bool {
    !matches!(kind, EngineKind::RnNoise | EngineKind::Off)
}

#[allow(clippy::too_many_arguments)]
fn ai_loop(
    kind: EngineKind,
    mut primary: Box<dyn Denoiser>,
    mut fallback: Option<Box<dyn Denoiser>>,
    mut voice_filter: Option<VoiceFilter>,
    mut gate: IdleGate,
    (mut rx, mut tx): (Consumer<Block>, Producer<Block>),
    shared: &AiShared,
    stats: &Stats,
) {
    let mut applied_reduction = u32::MAX;
    let mut comeback = Comeback::new();
    while !shared.shutdown.load(Relaxed) {
        let reduction = shared.max_reduction_db.load(Relaxed);
        if reduction != applied_reduction {
            let db = f32::from_bits(reduction);
            primary.set_max_reduction(db);
            if let Some(fb) = fallback.as_mut() {
                fb.set_max_reduction(db);
            }
            if let Some(v) = voice_filter.as_mut() {
                v.set_max_reduction(db);
            }
            applied_reduction = reduction;
        }
        // On the RNNoise fallback the CPU is already short: skip the voice model too.
        let falling_back = shared.fallback.load(Relaxed);
        let voices = voice_filter.as_mut().filter(|_| shared.voices.load(Relaxed) && !falling_back);
        let extra_us = voices.as_ref().map_or(0, |v| (v.latency_ms() * 1000.0) as u32);
        stats.voices_latency_us.store(extra_us, Relaxed);
        while rx.slots() > MAX_BACKLOG {
            let _ = rx.pop();
            stats.ai_skipped.fetch_add(1, Relaxed);
        }
        let Ok(mut block) = rx.pop() else {
            thread::park_timeout(Duration::from_millis(2));
            continue;
        };

        // Fallen back: now and then see if the chosen model can keep up again.
        let mut returning = None;
        if comeback.trying(falling_back) {
            let mut copy = block.data;
            let t = Instant::now();
            let ok = primary.process(&mut copy).is_ok();
            if comeback.tried(t.elapsed(), ok) {
                returning = Some(copy);
            }
        }

        let denoiser = match fallback.as_mut() {
            Some(fb) if falling_back => fb,
            _ => &mut primary,
        };
        let mut voices = voices;
        let idle_on = shared.idle.load(Relaxed);
        gate.set_after_ms(f32::from_bits(shared.idle_after_ms.load(Relaxed)));
        let t = Instant::now();
        let mut errors = 0;
        // Smart idle: during long silence the model is skipped (see idle.rs).
        let step = gate.process(&mut block.data, idle_on, f32::from_bits(applied_reduction), |b| {
            let raw = *b;
            if denoiser.process(b).is_err() {
                *b = raw;
                errors += 1;
            }
            if let Some(v) = voices.as_mut() {
                // Leaves a valid, in-time block even when the model fails.
                if v.process(b).is_err() {
                    errors += 1;
                }
            }
        });
        stats.ai_errors.fetch_add(errors, Relaxed);
        stats.ai_idle.store(step.idle, Relaxed);
        if step.idle {
            stats.ai_idle_blocks.fetch_add(1, Relaxed);
        }
        stats.record_ai_time(t.elapsed());
        if let Some(back) = returning {
            crate::idle::crossfade(&mut block.data, &back);
            stats.set_engine(kind);
            shared.fallback.store(false, Relaxed);
        }

        // A full queue means the output side stopped draining (shutting down): drop.
        let _ = tx.push(block);
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// Both ends of the AI link without a thread; the test plays the AI.
    pub(crate) struct FakeAi {
        pub inbox: Consumer<Block>,
        pub outbox: Producer<Block>,
    }

    pub(crate) fn fake(can_fallback: bool) -> (AiSender, AiReceiver, FakeAi) {
        let (to_ai, inbox) = RingBuffer::<Block>::new(QUEUE_BLOCKS);
        let (outbox, from_ai) = RingBuffer::<Block>::new(QUEUE_BLOCKS);
        (
            AiSender { tx: to_ai, thread: thread::current() },
            AiReceiver { rx: from_ai, shared: Arc::new(AiShared::default()), can_fallback },
            FakeAi { inbox, outbox },
        )
    }

    impl FakeAi {
        /// Process everything queued by adding `add` to every sample.
        pub(crate) fn run(&mut self, add: f32) {
            while let Ok(mut b) = self.inbox.pop() {
                b.data.iter_mut().for_each(|s| *s += add);
                self.outbox.push(b).unwrap();
            }
        }

        /// Drop everything queued (a stalled or very slow model).
        pub(crate) fn lose_all(&mut self) {
            while self.inbox.pop().is_ok() {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAST: Duration = Duration::from_millis(1);

    /// Blocks until the model is back, with every try taking `took`.
    fn blocks_until_back(c: &mut Comeback, took: Duration) -> Option<u32> {
        (1..=20_000).find(|_| c.trying(true) && c.tried(took, true))
    }

    #[test]
    fn the_chosen_model_comes_back_after_a_busy_moment() {
        let mut c = Comeback::new();
        assert!(!c.trying(false));
        assert_eq!(blocks_until_back(&mut c, FAST), Some(FIRST_WAIT + TRIAL_BLOCKS - 1));
    }

    #[test]
    fn a_slow_pc_is_tried_less_and_less_often() {
        let mut c = Comeback::new();
        assert_eq!(blocks_until_back(&mut c, TRIAL_LIMIT * 2), None);
        assert_eq!(c.wait, LONGEST_WAIT);
        // Falling back again right after a return waits longer than the first time.
        let mut c = Comeback::new();
        blocks_until_back(&mut c, FAST);
        c.trying(false);
        assert_eq!(blocks_until_back(&mut c, FAST), Some(2 * FIRST_WAIT + TRIAL_BLOCKS - 1));
        // A minute without trouble forgets it.
        (0..STEADY_AFTER).for_each(|_| _ = c.trying(false));
        assert_eq!(blocks_until_back(&mut c, FAST), Some(FIRST_WAIT + TRIAL_BLOCKS - 1));
    }

    /// The real thread, told to fall back while the PC is fine: it returns to the model by itself.
    #[test]
    fn the_ai_thread_returns_from_the_fallback() {
        let (tx, rx) = RingBuffer::<Block>::new(QUEUE_BLOCKS);
        let (out, mut played) = RingBuffer::<Block>::new(QUEUE_BLOCKS);
        let (shared, stats) = (Arc::new(AiShared::new(30.0, false)), Arc::new(Stats::default()));
        shared.fallback.store(true, Relaxed);
        stats.set_engine(EngineKind::RnNoise);
        let (s, st) = (shared.clone(), stats.clone());
        let t = thread::spawn(move || {
            let gate = IdleGate::new(0.0);
            ai_loop(EngineKind::DEFAULT, Box::new(RnNoise::new()), Some(Box::new(RnNoise::new())), None, gate, (rx, out), &s, &st);
        });
        let mut tx = tx;
        for seq in 0..u64::from(FIRST_WAIT + TRIAL_BLOCKS + 50) {
            while tx.push(Block { seq, data: [0.01; BLOCK_SIZE] }).is_err() {}
            t.thread().unpark();
            let until = Instant::now() + Duration::from_secs(2);
            while played.pop().is_err() {
                assert!(Instant::now() < until, "every block comes back");
                thread::yield_now();
            }
        }
        shared.shutdown.store(true, Relaxed);
        t.join().unwrap();
        assert!(!shared.fallback.load(Relaxed));
        assert_eq!(stats.snapshot().engine, EngineKind::DEFAULT);
    }
}
