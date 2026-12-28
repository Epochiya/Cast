//! Bypass: hear the raw mic instead of Cast's processing, live and without a click (the A/B switch).
//!
//! The mic (before input gain) always runs through a delay line as long as the processed path's own
//! delay, so both versions of a word line up and switching is a 10 ms crossfade, not a jump.
//! The AI and the chain keep running, so switching back is instant too. Runs on the output thread:
//! no allocation, no locks.

use std::sync::atomic::Ordering::Relaxed;

use crate::idle::NoiseMeter;
use crate::seam::{crossfade, DelayLine};
use crate::{Stats, BLOCK_SIZE};

pub(crate) struct Bypass {
    line: DelayLine,
    delay: usize,
    /// 0 = processed, 1 = mic.
    mix: f32,
}

impl Bypass {
    pub fn new() -> Self {
        Self { line: DelayLine::new(), delay: 0, mix: 0.0 }
    }

    /// Takes the newest mic block and returns the one `delay` samples older. Call once per block, also
    /// while not bypassed. A new `delay` (the engine fell back to a faster model) waits until the mic
    /// isn't being heard, or it would jump.
    pub fn delayed(&mut self, mic: &[f32; BLOCK_SIZE], delay: usize) -> [f32; BLOCK_SIZE] {
        if self.mix == 0.0 {
            self.delay = delay;
        }
        self.line.next(mic, self.delay)
    }

    /// Fades `block` (processed) to `mic` (from [`Self::delayed`]) while `on`, and back when not.
    pub fn mix(&mut self, block: &mut [f32; BLOCK_SIZE], mic: &[f32; BLOCK_SIZE], on: bool) {
        let step = 1.0 / BLOCK_SIZE as f32;
        for (s, &m) in block.iter_mut().zip(mic) {
            self.mix = if on { (self.mix + step).min(1.0) } else { (self.mix - step).max(0.0) };
            *s = *s * (1.0 - self.mix) + m * self.mix;
        }
    }
}

/// The end of the processed path, live and offline: measures the noise before and after Cast, then
/// applies the bypass.
pub(crate) struct Tail {
    bypass: Bypass,
    noise: NoiseMeter,
    /// Mic of a skipped block, to fade from (`skip`).
    skipped: Option<[f32; BLOCK_SIZE]>,
}

impl Tail {
    pub fn new() -> Self {
        Self { bypass: Bypass::new(), noise: NoiseMeter::default(), skipped: None }
    }

    /// A block left out to catch up with the clock: the next one fades in from it.
    pub fn skip(&mut self, mic: &[f32; BLOCK_SIZE], delay: usize) {
        let mic = self.bypass.delayed(mic, delay);
        self.skipped.get_or_insert(mic);
    }

    /// `block`: Cast's output. `mic`: the raw mic block that entered the path with it. `quiet`: no voice
    /// in it. `delay`: the processed path's delay in samples. The noise is measured before the bypass,
    /// so the numbers keep describing Cast's processing while the raw mic is heard.
    pub fn process(
        &mut self,
        block: &mut [f32; BLOCK_SIZE],
        mic: &[f32; BLOCK_SIZE],
        quiet: bool,
        delay: usize,
        stats: &Stats,
    ) {
        let mut mic = self.bypass.delayed(mic, delay);
        if let Some(from) = self.skipped.take() {
            crossfade(&from, &mut mic);
        }
        let gain = stats.fixed_gain_db.load() + stats.agc_gain_db.load();
        if let Some((before, after)) = self.noise.update(&mic, block, quiet, gain) {
            stats.noise_in_db.store(before);
            stats.noise_out_db.store(after);
        }
        self.bypass.mix(block, &mic, stats.bypassed.load(Relaxed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Samples count up, so a delay or a jump is visible as a number.
    fn ramp(n: usize) -> [f32; BLOCK_SIZE] {
        std::array::from_fn(|i| (n * BLOCK_SIZE + i) as f32)
    }

    #[test]
    fn mic_is_delayed_by_exactly_the_paths_delay() {
        let mut b = Bypass::new();
        for n in 0..40 {
            let out = b.delayed(&ramp(n), 1675);
            for (i, &v) in out.iter().enumerate() {
                let want = (n * BLOCK_SIZE + i) as f32 - 1675.0;
                assert_eq!(v, want.max(0.0));
            }
        }
    }

    #[test]
    fn fades_over_one_block_each_way() {
        let mut b = Bypass::new();
        let mut block = [1.0; BLOCK_SIZE];
        b.mix(&mut block, &[0.0; BLOCK_SIZE], true);
        assert!(block.windows(2).all(|w| w[0] >= w[1] && w[0] - w[1] < 0.003));
        assert!(block[BLOCK_SIZE - 1].abs() < 1e-4);
        let mut block = [1.0; BLOCK_SIZE];
        b.mix(&mut block, &[0.0; BLOCK_SIZE], true);
        assert!(block.iter().all(|s| s.abs() < 1e-4), "only the mic once faded");
        let mut block = [1.0; BLOCK_SIZE];
        b.mix(&mut block, &[0.0; BLOCK_SIZE], false);
        assert!(block.windows(2).all(|w| w[1] >= w[0]));
        let mut block = [1.0; BLOCK_SIZE];
        b.mix(&mut block, &[0.0; BLOCK_SIZE], false);
        assert_eq!(block, [1.0; BLOCK_SIZE], "untouched when off");
    }

    #[test]
    fn a_new_delay_waits_until_the_mic_is_not_heard() {
        let mut b = Bypass::new();
        for n in 0..10 {
            let mic = b.delayed(&ramp(n), 960);
            b.mix(&mut [0.0; BLOCK_SIZE], &mic, true);
        }
        // The engine fell back while bypassed: keep the old delay.
        let mic = b.delayed(&ramp(10), 480);
        assert_eq!(mic[0], (10 * BLOCK_SIZE - 960) as f32);
        for n in 11..13 {
            let mic = b.delayed(&ramp(n), 480);
            b.mix(&mut [0.0; BLOCK_SIZE], &mic, false);
        }
        let mic = b.delayed(&ramp(13), 480);
        assert_eq!(mic[0], (13 * BLOCK_SIZE - 480) as f32);
    }
}
