use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering::Relaxed};
use std::time::Duration;

use crate::EngineKind;

/// An f32 stored in an `AtomicU32`. `fetch_max`/`take` are for non-negative values only: their
/// bit patterns sort the same way as the numbers, so a max on the bits is a max on the values.
#[derive(Default)]
pub struct AtomicF32(AtomicU32);

impl AtomicF32 {
    pub fn fetch_max(&self, v: f32) {
        // Skips 0, -0.0 (whose sign bit would sort above every positive value) and NaN.
        if v > 0.0 {
            self.0.fetch_max(v.to_bits(), Relaxed);
        }
    }

    pub fn store(&self, v: f32) {
        self.0.store(v.to_bits(), Relaxed);
    }

    pub fn load(&self) -> f32 {
        f32::from_bits(self.0.load(Relaxed))
    }

    /// Read and reset to 0 (peak-hold since the last read).
    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Relaxed))
    }
}

/// Counters the audio and AI threads write and the UI/CLI reads. All relaxed atomics: cheap, and
/// nothing here orders other memory.
#[derive(Default)]
pub struct Stats {
    pub in_peak: AtomicF32,
    pub out_peak: AtomicF32,
    /// Blocks sent to the output.
    pub blocks: AtomicU64,
    /// Blocks dropped because the output ring was full (output not draining).
    pub overruns: AtomicU64,
    /// Output callbacks that ran out of audio and played silence.
    pub underruns: AtomicU64,
    /// Samples discarded to stop the two device clocks from building up delay.
    pub drift_drops: AtomicU64,
    /// Slowest audio-thread processor call since the last read, in nanoseconds.
    pub process_ns_max: AtomicU64,
    /// Samples waiting in the output ring at the last output callback.
    pub buffered: AtomicU32,
    /// Capture-to-callback delay of the input device, microseconds.
    pub input_latency_us: AtomicU32,
    /// Callback-to-playback delay of the output device, microseconds.
    pub output_latency_us: AtomicU32,

    /// Output muted (also push-to-talk released). Meters keep reading while muted.
    pub muted: AtomicBool,
    /// Engine currently processing (changes on fallback). See [`EngineKind`].
    pub engine: AtomicU8,
    /// Times the watchdog switched to RNNoise.
    pub fallbacks: AtomicU64,
    /// Blocks the AI had not finished when they were due; raw audio went out instead.
    pub ai_misses: AtomicU64,
    /// Blocks the AI skipped to catch up after falling behind.
    pub ai_skipped: AtomicU64,
    /// Blocks where the model returned an error (raw passed through).
    pub ai_errors: AtomicU64,
    /// Delay of the other-voices stage while it runs (0 when off), microseconds.
    pub voices_latency_us: AtomicU32,
    pub ai_ns_max: AtomicU64,
    pub ai_ns_total: AtomicU64,
    pub ai_blocks: AtomicU64,

    // Chain meters: most reduction since the last read (dB, >= 0), current AGC gain, loudness.
    pub expander_gr: AtomicF32,
    pub plosive_gr: AtomicF32,
    pub deesser_gr: AtomicF32,
    pub compressor_gr: AtomicF32,
    pub limiter_gr: AtomicF32,
    pub agc_gain_db: AtomicF32,
    /// Short-term (3 s) loudness of the output, LUFS.
    pub lufs: AtomicF32,
    /// Blocks treated as breaths.
    pub breaths: AtomicU64,

    /// Smart idle: the AI thread is skipping the model (long silence).
    pub ai_idle: AtomicBool,
    /// Blocks the model was skipped for.
    pub ai_idle_blocks: AtomicU64,
    /// Auto-adapt: the room is far from what the preset's scan measured, for a while.
    pub env_changed: AtomicBool,
    /// Room floor now and the floor it is compared with, dBFS (0.0 = not known yet).
    pub env_floor_db: AtomicF32,
    pub env_baseline_db: AtomicF32,
    /// The active preset's scan floor (`ChainParams::room.floor_dbfs`), for the input thread; 0.0 = none.
    pub(crate) room_floor_db: AtomicF32,

    /// Bypass on: the raw mic goes out, delayed to match (bypass.rs). Mute still wins.
    pub bypassed: AtomicBool,
    /// The mic stream stopped with an error; see `Engine::take_input_error`.
    pub(crate) input_error: AtomicBool,
    /// Background level of the mic and of the output with Cast's own gain taken out, dBFS (0.0 = not
    /// known yet). Same blocks, non-speech only: the difference is the noise Cast removes.
    pub noise_in_db: AtomicF32,
    pub noise_out_db: AtomicF32,
    /// Input gain + compressor makeup now set, dB: what `noise_out_db` takes out besides the AGC.
    pub(crate) fixed_gain_db: AtomicF32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StatsSnapshot {
    pub in_peak: f32,
    pub out_peak: f32,
    pub blocks: u64,
    pub overruns: u64,
    pub underruns: u64,
    pub drift_drops: u64,
    pub process_us_max: f32,
    pub buffered_ms: f32,
    pub input_latency_ms: f32,
    pub output_latency_ms: f32,
    pub muted: bool,
    pub engine: EngineKind,
    pub fallbacks: u64,
    pub ai_misses: u64,
    pub ai_skipped: u64,
    pub ai_errors: u64,
    /// Delay of the other-voices stage while it runs (0 when off).
    pub voices_latency_ms: f32,
    /// Slowest model call since the last read.
    pub ai_us_max: f32,
    /// Average model call over the whole run.
    pub ai_us_avg: f32,
    pub expander_gr: f32,
    pub plosive_gr: f32,
    pub deesser_gr: f32,
    pub compressor_gr: f32,
    pub limiter_gr: f32,
    pub agc_gain_db: f32,
    pub lufs: f32,
    pub breaths: u64,
    /// The AI is idling (model skipped during silence).
    pub ai_idle: bool,
    pub ai_idle_blocks: u64,
    /// The room changed a lot from the preset's scan: offer a quick re-tune.
    pub env_changed: bool,
    /// Room floor now, and what it is compared with (the scan's, or the start of the run's), dBFS.
    pub env_floor_db: Option<f32>,
    pub env_baseline_db: Option<f32>,
    pub bypassed: bool,
    /// Background level of the mic and of Cast's output, dBFS, both without Cast's own gain.
    pub noise_in_db: Option<f32>,
    pub noise_out_db: Option<f32>,
}

impl StatsSnapshot {
    /// Mic-to-virtual-mic delay: input device + queue (the AI works inside this window)
    /// + the model's own delay (and the voice stage's) + the chain's limiter lookahead + output device.
    pub fn total_latency_ms(&self) -> f32 {
        self.input_latency_ms
            + self.buffered_ms
            + self.engine.algorithmic_latency_ms()
            + self.voices_latency_ms
            + crate::dsp::chain::CHAIN_LATENCY_MS
            + self.output_latency_ms
    }

    /// Model time per 10 ms block as a fraction of real time (1.0 = just keeping up).
    pub fn ai_real_time_factor(&self) -> f32 {
        self.ai_us_avg / 10_000.0
    }
}

impl Stats {
    /// Read everything; peaks and slowest-call times reset on each read.
    pub fn snapshot(&self) -> StatsSnapshot {
        let ms = |samples: u32| samples as f32 * 1000.0 / crate::SAMPLE_RATE as f32;
        let ai_blocks = self.ai_blocks.load(Relaxed);
        StatsSnapshot {
            in_peak: self.in_peak.take(),
            out_peak: self.out_peak.take(),
            blocks: self.blocks.load(Relaxed),
            overruns: self.overruns.load(Relaxed),
            underruns: self.underruns.load(Relaxed),
            drift_drops: self.drift_drops.load(Relaxed),
            process_us_max: self.process_ns_max.swap(0, Relaxed) as f32 / 1000.0,
            buffered_ms: ms(self.buffered.load(Relaxed)),
            input_latency_ms: self.input_latency_us.load(Relaxed) as f32 / 1000.0,
            output_latency_ms: self.output_latency_us.load(Relaxed) as f32 / 1000.0,
            muted: self.muted.load(Relaxed),
            engine: EngineKind::from_index(self.engine.load(Relaxed)),
            fallbacks: self.fallbacks.load(Relaxed),
            ai_misses: self.ai_misses.load(Relaxed),
            ai_skipped: self.ai_skipped.load(Relaxed),
            ai_errors: self.ai_errors.load(Relaxed),
            voices_latency_ms: self.voices_latency_us.load(Relaxed) as f32 / 1000.0,
            ai_us_max: self.ai_ns_max.swap(0, Relaxed) as f32 / 1000.0,
            ai_us_avg: if ai_blocks == 0 {
                0.0
            } else {
                self.ai_ns_total.load(Relaxed) as f32 / ai_blocks as f32 / 1000.0
            },
            expander_gr: self.expander_gr.take(),
            plosive_gr: self.plosive_gr.take(),
            deesser_gr: self.deesser_gr.take(),
            compressor_gr: self.compressor_gr.take(),
            limiter_gr: self.limiter_gr.take(),
            agc_gain_db: self.agc_gain_db.load(),
            lufs: self.lufs.load(),
            breaths: self.breaths.load(Relaxed),
            ai_idle: self.ai_idle.load(Relaxed),
            ai_idle_blocks: self.ai_idle_blocks.load(Relaxed),
            env_changed: self.env_changed.load(Relaxed),
            env_floor_db: known(self.env_floor_db.load()),
            env_baseline_db: known(self.env_baseline_db.load()),
            bypassed: self.bypassed.load(Relaxed),
            noise_in_db: known(self.noise_in_db.load()),
            noise_out_db: known(self.noise_out_db.load()),
        }
    }

    /// Delay of the processed path past the queue, in samples: model + voice stage + limiter lookahead.
    pub(crate) fn path_delay(&self) -> usize {
        samples(self.ai_delay_ms() + crate::dsp::chain::CHAIN_LATENCY_MS)
    }

    /// The AI's part of it: how much older than the mic its answers are, in samples.
    pub(crate) fn ai_delay(&self) -> usize {
        samples(self.ai_delay_ms())
    }

    fn ai_delay_ms(&self) -> f32 {
        EngineKind::from_index(self.engine.load(Relaxed)).algorithmic_latency_ms()
            + self.voices_latency_us.load(Relaxed) as f32 / 1000.0
    }

    pub(crate) fn set_engine(&self, kind: EngineKind) {
        self.engine.store(kind.index(), Relaxed);
    }

    pub(crate) fn record_ai_time(&self, d: Duration) {
        let ns = d.as_nanos() as u64;
        self.ai_ns_max.fetch_max(ns, Relaxed);
        self.ai_ns_total.fetch_add(ns, Relaxed);
        self.ai_blocks.fetch_add(1, Relaxed);
    }
}

fn samples(ms: f32) -> usize {
    (ms * crate::SAMPLE_RATE as f32 / 1000.0).round() as usize
}

/// dB values kept in an `AtomicF32` use 0.0 for "not known" (no real floor is 0 dBFS).
fn known(db: f32) -> Option<f32> {
    (db != 0.0 && db.is_finite()).then_some(db)
}

/// Linear amplitude to dBFS, floored at -96 dB.
pub fn to_dbfs(x: f32) -> f32 {
    if x <= 1.585e-5 {
        -96.0
    } else {
        20.0 * x.log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_hold_and_reset() {
        let p = AtomicF32::default();
        p.fetch_max(0.25);
        p.fetch_max(0.5);
        p.fetch_max(0.1);
        assert_eq!(p.take(), 0.5);
        assert_eq!(p.take(), 0.0);
    }

    #[test]
    fn dbfs() {
        assert!((to_dbfs(1.0)).abs() < 1e-6);
        assert!((to_dbfs(0.5) + 6.0206).abs() < 1e-3);
        assert_eq!(to_dbfs(0.0), -96.0);
    }

    #[test]
    fn ai_timing_average_and_latency() {
        let s = Stats::default();
        s.record_ai_time(Duration::from_micros(1000));
        s.record_ai_time(Duration::from_micros(3000));
        s.set_engine(EngineKind::DeepFilterLl);
        s.buffered.store(480, Relaxed); // 10 ms queued
        let snap = s.snapshot();
        assert!((snap.ai_us_avg - 2000.0).abs() < 1.0);
        assert!((snap.ai_us_max - 3000.0).abs() < 1.0);
        assert!((snap.ai_real_time_factor() - 0.2).abs() < 1e-4);
        assert_eq!(snap.engine, EngineKind::DeepFilterLl);
        let chain = crate::dsp::chain::CHAIN_LATENCY_MS;
        assert!((snap.total_latency_ms() - 20.0 - chain).abs() < 1e-3);
        s.voices_latency_us.store(13_000, Relaxed);
        assert!((s.snapshot().total_latency_ms() - 33.0 - chain).abs() < 1e-3);
    }
}
