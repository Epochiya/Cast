use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

/// An f32 stored in an `AtomicU32`. Only used for non-negative values, whose bit patterns sort
/// the same way as the numbers, so `fetch_max` on the bits is a max on the values.
#[derive(Default)]
pub struct AtomicF32(AtomicU32);

impl AtomicF32 {
    pub fn fetch_max(&self, v: f32) {
        debug_assert!(v >= 0.0);
        self.0.fetch_max(v.to_bits(), Relaxed);
    }

    /// Read and reset to 0 (peak-hold since the last read).
    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Relaxed))
    }
}

/// Counters the audio threads write and the UI/CLI reads. All relaxed atomics: cheap, and
/// nothing here orders other memory.
#[derive(Default)]
pub struct Stats {
    pub in_peak: AtomicF32,
    pub out_peak: AtomicF32,
    /// Blocks run through the processor.
    pub blocks: AtomicU64,
    /// Blocks dropped because the ring was full (output not draining).
    pub overruns: AtomicU64,
    /// Output callbacks that ran out of audio and played silence.
    pub underruns: AtomicU64,
    /// Samples discarded to stop the two device clocks from building up delay.
    pub drift_drops: AtomicU64,
    /// Slowest processor call since the last read, in nanoseconds.
    pub process_ns_max: AtomicU64,
    /// Samples waiting in the ring at the last output callback.
    pub buffered: AtomicU32,
    /// Capture-to-callback delay of the input device, microseconds.
    pub input_latency_us: AtomicU32,
    /// Callback-to-playback delay of the output device, microseconds.
    pub output_latency_us: AtomicU32,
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
}

impl StatsSnapshot {
    /// Mic-to-virtual-mic delay that Cast adds and can see: input device + ring + output device.
    pub fn total_latency_ms(&self) -> f32 {
        self.input_latency_ms + self.buffered_ms + self.output_latency_ms
    }
}

impl Stats {
    /// Read everything; peaks and the slowest-block time reset on each read.
    pub fn snapshot(&self) -> StatsSnapshot {
        let ms = |samples: u32| samples as f32 * 1000.0 / crate::SAMPLE_RATE as f32;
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
        }
    }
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
}
