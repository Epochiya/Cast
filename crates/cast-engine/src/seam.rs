//! Joining audio that doesn't follow on from what was played, without a click and without delay.
//!
//! When the next block is missing or comes from somewhere else, there is nothing left to fade *out*. So
//! the last block is played on backwards while it fades: it starts at exactly the sample that was heard
//! last. All of this runs on the output thread: no allocation, no locks.

use crate::BLOCK_SIZE;

type Samples = [f32; BLOCK_SIZE];

/// Length of these fades: 5 ms.
pub(crate) const SEAM: usize = BLOCK_SIZE / 2;

/// How far into a fade sample `i` is, 0..1.
fn along(i: usize, length: usize) -> f32 {
    ((i + 1) as f32 / length as f32).min(1.0)
}

/// Sample `i` of what to play after `last` when nothing follows: a 5 ms tail, then silence.
pub(crate) fn tail(last: &Samples, i: usize) -> f32 {
    if i >= SEAM {
        return 0.0;
    }
    last[BLOCK_SIZE - 1 - i] * (1.0 - along(i, SEAM))
}

/// Gain of sample `i` after silence: a 5 ms fade in.
pub(crate) fn rise(i: usize) -> f32 {
    along(i, SEAM)
}

/// `next` was not recorded right after `last`: fade it in over `last`'s tail.
pub(crate) fn splice(last: &Samples, next: &mut Samples) {
    for (i, s) in next.iter_mut().enumerate().take(SEAM) {
        *s = *s * along(i, SEAM) + tail(last, i);
    }
}

/// Fades from one version of the same moment to another over the whole block.
pub(crate) fn crossfade(from: &Samples, to: &mut Samples) {
    for (i, (s, &f)) in to.iter_mut().zip(from).enumerate() {
        let t = along(i, BLOCK_SIZE);
        *s = *s * t + f * (1.0 - t);
    }
}

/// The recent past, to read back a fixed time later.
pub(crate) struct DelayLine {
    line: Box<[f32]>,
    write: usize,
}

impl DelayLine {
    /// Samples it can hold (~340 ms).
    const LENGTH: usize = 16_384;

    pub fn new() -> Self {
        Self { line: vec![0.0; Self::LENGTH].into_boxed_slice(), write: 0 }
    }

    /// Takes the newest block and returns the one `delay` samples older.
    pub fn next(&mut self, block: &Samples, delay: usize) -> Samples {
        let delay = delay.min(Self::LENGTH - 1);
        let mut out = [0.0; BLOCK_SIZE];
        for (o, &s) in out.iter_mut().zip(block) {
            self.line[self.write] = s;
            *o = self.line[(self.write + Self::LENGTH - delay) % Self::LENGTH];
            self.write = (self.write + 1) % Self::LENGTH;
        }
        out
    }
}
