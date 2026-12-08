//! The AI thread and the audio-side watchdog that feeds it.
//!
//! Audio thread, every 10 ms block `n`:
//!   1. keeps the raw block in a short history and sends it to the AI thread,
//!   2. releases the oldest unreleased block: the AI's processed version if it has arrived, or,
//!      once it is `DEADLINE_BLOCKS` late, the raw version (so the user is never silent),
//!   3. after `FALLBACK_AFTER` late blocks in a row, asks the AI thread to switch to RNNoise.
//!
//! The AI thread may allocate and take its time; the audio thread never waits for it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

use rtrb::{Consumer, Producer, RingBuffer};

use crate::denoise::{self, Denoiser, EngineKind, RnNoise};
use crate::{Result, Stats, BLOCK_SIZE};

/// How late (in blocks after it was captured) a block may be before raw audio is sent instead.
pub(crate) const DEADLINE_BLOCKS: u64 = 3;
/// Late blocks in a row before falling back from the chosen model to RNNoise.
pub(crate) const FALLBACK_AFTER: u32 = 3;
/// Raw blocks kept for the deadline path. Must exceed `DEADLINE_BLOCKS`.
const HISTORY: usize = 8;
/// Queue depth both ways between the threads.
const QUEUE_BLOCKS: usize = 16;

#[derive(Clone, Copy)]
pub(crate) struct Block {
    pub seq: u64,
    pub data: [f32; BLOCK_SIZE],
}

#[derive(Default)]
pub(crate) struct AiShared {
    pub shutdown: AtomicBool,
    pub fallback: AtomicBool,
}

/// Owner side of the AI thread; stops and joins it on drop.
pub(crate) struct AiThread {
    handle: Option<JoinHandle<()>>,
    shared: Arc<AiShared>,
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

/// Start the AI thread with `kind`. Models load on that thread; load errors come back here.
pub(crate) fn start(kind: EngineKind, models: PathBuf, stats: Arc<Stats>) -> Result<(AiThread, AiLink)> {
    let (to_ai, ai_rx) = RingBuffer::<Block>::new(QUEUE_BLOCKS);
    let (ai_tx, from_ai) = RingBuffer::<Block>::new(QUEUE_BLOCKS);
    let shared = Arc::new(AiShared::default());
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
        let fallback: Option<Box<dyn Denoiser>> =
            if kind == EngineKind::RnNoise { None } else { Some(Box::new(RnNoise::new())) };
        stats.set_engine(kind);
        let _ = ready_tx.send(Ok(()));
        ai_loop(primary, fallback, ai_rx, ai_tx, &thread_shared, &stats);
    })?;

    match ready_rx.recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(e.into()),
        Err(_) => return Err("AI thread exited while loading the model".into()),
    }

    let link = AiLink::new(to_ai, from_ai, handle.thread().clone(), shared.clone(), kind != EngineKind::RnNoise);
    Ok((AiThread { handle: Some(handle), shared }, link))
}

fn ai_loop(
    mut primary: Box<dyn Denoiser>,
    mut fallback: Option<Box<dyn Denoiser>>,
    mut rx: Consumer<Block>,
    mut tx: Producer<Block>,
    shared: &AiShared,
    stats: &Stats,
) {
    while !shared.shutdown.load(Relaxed) {
        // Anything this far behind will be released raw anyway: skip it and catch up.
        while rx.slots() > DEADLINE_BLOCKS as usize {
            let _ = rx.pop();
            stats.ai_skipped.fetch_add(1, Relaxed);
        }
        let Ok(mut block) = rx.pop() else {
            thread::park_timeout(Duration::from_millis(2));
            continue;
        };

        let denoiser = match fallback.as_mut() {
            Some(fb) if shared.fallback.load(Relaxed) => fb,
            _ => &mut primary,
        };
        let raw = block.data;
        let t = Instant::now();
        if denoiser.process(&mut block.data).is_err() {
            block.data = raw;
            stats.ai_errors.fetch_add(1, Relaxed);
        }
        stats.record_ai_time(t.elapsed());

        // A full queue means the audio side stopped draining (shutting down): drop.
        let _ = tx.push(block);
    }
}

/// Audio-thread end of the AI link. Never blocks.
pub(crate) struct AiLink {
    to_ai: Producer<Block>,
    from_ai: Consumer<Block>,
    ai_thread: Thread,
    shared: Arc<AiShared>,
    can_fallback: bool,
    history: Box<[[f32; BLOCK_SIZE]; HISTORY]>,
    pending: Option<Block>,
    next_out: u64,
    late_in_row: u32,
}

impl AiLink {
    fn new(
        to_ai: Producer<Block>,
        from_ai: Consumer<Block>,
        ai_thread: Thread,
        shared: Arc<AiShared>,
        can_fallback: bool,
    ) -> Self {
        Self {
            to_ai,
            from_ai,
            ai_thread,
            shared,
            can_fallback,
            history: Box::new([[0.0; BLOCK_SIZE]; HISTORY]),
            pending: None,
            next_out: 0,
            late_in_row: 0,
        }
    }

    /// Hand raw block `seq` to the AI and pass every block that is ready (in order) to `emit`.
    pub(crate) fn step(
        &mut self,
        seq: u64,
        raw: &[f32; BLOCK_SIZE],
        stats: &Stats,
        mut emit: impl FnMut(&[f32; BLOCK_SIZE]),
    ) {
        self.history[(seq % HISTORY as u64) as usize] = *raw;
        if self.to_ai.push(Block { seq, data: *raw }).is_err() {
            stats.ai_skipped.fetch_add(1, Relaxed);
        }
        self.ai_thread.unpark();

        while self.next_out <= seq {
            // Find the AI's result for `next_out`, dropping any that arrived after their deadline.
            while self.pending.as_ref().map_or(true, |b| b.seq < self.next_out) {
                match self.from_ai.pop() {
                    Ok(b) => self.pending = Some(b),
                    Err(_) => {
                        self.pending = None;
                        break;
                    }
                }
            }

            let lag = seq - self.next_out;
            match &self.pending {
                Some(b) if b.seq == self.next_out => {
                    stats.ai_wait_blocks.store(lag as u32, Relaxed);
                    self.late_in_row = 0;
                    emit(&b.data);
                    self.pending = None;
                }
                _ if lag >= DEADLINE_BLOCKS => {
                    stats.ai_misses.fetch_add(1, Relaxed);
                    self.late_in_row += 1;
                    if self.late_in_row >= FALLBACK_AFTER
                        && self.can_fallback
                        && !self.shared.fallback.swap(true, Relaxed)
                    {
                        stats.fallbacks.fetch_add(1, Relaxed);
                        stats.set_engine(EngineKind::RnNoise);
                    }
                    emit(&self.history[(self.next_out % HISTORY as u64) as usize]);
                }
                _ => break,
            }
            self.next_out += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rig {
        link: AiLink,
        ai_rx: Consumer<Block>,
        ai_tx: Producer<Block>,
        stats: Stats,
    }

    fn rig() -> Rig {
        let (to_ai, ai_rx) = RingBuffer::<Block>::new(QUEUE_BLOCKS);
        let (ai_tx, from_ai) = RingBuffer::<Block>::new(QUEUE_BLOCKS);
        let link = AiLink::new(to_ai, from_ai, thread::current(), Arc::new(AiShared::default()), true);
        Rig { link, ai_rx, ai_tx, stats: Stats::default() }
    }

    fn raw(v: f32) -> [f32; BLOCK_SIZE] {
        [v; BLOCK_SIZE]
    }

    impl Rig {
        /// Capture block `seq` (value = seq) and return the first sample of every released block.
        fn capture(&mut self, seq: u64) -> Vec<f32> {
            let mut out = Vec::new();
            let r = raw(seq as f32);
            self.link.step(seq, &r, &self.stats, |b| out.push(b[0]));
            out
        }
        /// Fake AI: process everything queued by adding 1000.
        fn run_ai(&mut self) {
            while let Ok(mut b) = self.ai_rx.pop() {
                b.data.iter_mut().for_each(|s| *s += 1000.0);
                self.ai_tx.push(b).unwrap();
            }
        }
    }

    #[test]
    fn processed_blocks_come_out_in_order_one_block_later() {
        let mut r = rig();
        assert_eq!(r.capture(0), Vec::<f32>::new());
        r.run_ai();
        assert_eq!(r.capture(1), vec![1000.0]);
        r.run_ai();
        assert_eq!(r.capture(2), vec![1001.0]);
        assert_eq!(r.stats.ai_misses.load(Relaxed), 0);
        assert_eq!(r.stats.ai_wait_blocks.load(Relaxed), 1);
    }

    #[test]
    fn stalled_ai_releases_raw_at_deadline_then_falls_back() {
        let mut r = rig();
        let mut released = Vec::new();
        for seq in 0..6 {
            released.extend(r.capture(seq));
        }
        // Blocks 0..=2 hit the 3-block deadline at captures 3..=5 and go out raw.
        assert_eq!(released, vec![0.0, 1.0, 2.0]);
        assert_eq!(r.stats.ai_misses.load(Relaxed), 3);
        assert!(r.link.shared.fallback.load(Relaxed));
        assert_eq!(r.stats.fallbacks.load(Relaxed), 1);
    }

    #[test]
    fn late_results_are_dropped_and_processing_resumes() {
        let mut r = rig();
        for seq in 0..4 {
            r.capture(seq); // block 0 released raw at capture 3
        }
        r.run_ai(); // results for 0..=3 arrive; 0 is stale
        assert_eq!(r.capture(4), vec![1001.0, 1002.0, 1003.0]);
        r.run_ai();
        assert_eq!(r.capture(5), vec![1004.0]);
        assert_eq!(r.stats.ai_misses.load(Relaxed), 1);
    }
}
