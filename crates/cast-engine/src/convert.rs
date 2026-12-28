//! Sample-rate conversion between a device and Cast's 48 kHz, so any device works as it is set up.
//!
//! A Kaiser-windowed sinc, 64 taps, read from a table with 256 steps between two samples and a straight
//! line between steps. It works in the audio callbacks: after `new`, nothing allocates or waits. At
//! 48 kHz it isn't used at all.

use crate::SAMPLE_RATE;

const TAPS: usize = 64;
const PHASES: usize = 256;
const BETA: f64 = 8.0;

/// Mono, one sample at a time: put input samples in when [`Self::needs_input`], then take one out.
pub(crate) struct Converter {
    /// `PHASES + 1` rows of `TAPS`, so the row after the last one exists.
    table: Vec<f32>,
    /// The last `TAPS` inputs, written twice so a window never wraps.
    history: [f32; 2 * TAPS],
    at: usize,
    /// Input samples per output sample.
    step: f64,
    /// Where the next output is, in input samples after the newest one but `TAPS / 2`. 1 or more: put one in.
    place: f64,
}

impl Converter {
    pub(crate) fn new(from: u32, to: u32) -> Self {
        // Going down, everything above the new rate's half must go.
        let cutoff = 0.5 * (to as f64 / from as f64).min(1.0) * 0.92;
        let half = TAPS as f64 / 2.0;
        let norm = bessel_i0(BETA);
        let mut table = Vec::with_capacity((PHASES + 1) * TAPS);
        for p in 0..=PHASES {
            let shift = p as f64 / PHASES as f64;
            let row: [f64; TAPS] = std::array::from_fn(|k| {
                let t = k as f64 - (half - 1.0) - shift;
                let x = 2.0 * std::f64::consts::PI * cutoff * t;
                let sinc = if x.abs() < 1e-9 { 1.0 } else { x.sin() / x };
                let r = (t / half).clamp(-1.0, 1.0);
                sinc * bessel_i0(BETA * (1.0 - r * r).sqrt()) / norm
            });
            let sum: f64 = row.iter().sum();
            table.extend(row.iter().map(|v| (v / sum) as f32));
        }
        Self { table, history: [0.0; 2 * TAPS], at: 0, step: from as f64 / to as f64, place: 1.0 }
    }

    pub(crate) fn needs_input(&self) -> bool {
        self.place >= 1.0
    }

    pub(crate) fn put(&mut self, x: f32) {
        self.history[self.at] = x;
        self.history[self.at + TAPS] = x;
        self.at = (self.at + 1) % TAPS;
        self.place -= 1.0;
    }

    pub(crate) fn take(&mut self) -> f32 {
        let p = self.place * PHASES as f64;
        let row = (p as usize).min(PHASES - 1);
        let mix = (p - row as f64) as f32;
        let (a, b) = self.table[row * TAPS..(row + 2) * TAPS].split_at(TAPS);
        let window = &self.history[self.at..self.at + TAPS];
        self.place += self.step;
        window.iter().zip(a.iter().zip(b)).map(|(x, (a, b))| x * (a + (b - a) * mix)).sum()
    }
}

/// Device side of a playback stream: `render` fills mono 48 kHz, every channel of the device gets it at
/// the device's own rate.
pub(crate) struct Playback {
    converter: Converter,
    ready: [f32; 64],
    next: usize,
}

impl Playback {
    /// `None` if the device runs at 48 kHz.
    pub(crate) fn new(device_rate: u32) -> Option<Self> {
        (device_rate != SAMPLE_RATE)
            .then(|| Self { converter: Converter::new(SAMPLE_RATE, device_rate), ready: [0.0; 64], next: 64 })
    }

    pub(crate) fn sample(&mut self, mut render: impl FnMut(&mut [f32])) -> f32 {
        while self.converter.needs_input() {
            if self.next == self.ready.len() {
                render(&mut self.ready);
                self.next = 0;
            }
            self.converter.put(self.ready[self.next]);
            self.next += 1;
        }
        self.converter.take()
    }
}

/// Mic side: a device's mono samples in, 48 kHz out.
pub(crate) struct Recording(Converter);

impl Recording {
    /// `None` if the device runs at 48 kHz.
    pub(crate) fn new(device_rate: u32) -> Option<Self> {
        (device_rate != SAMPLE_RATE).then(|| Self(Converter::new(device_rate, SAMPLE_RATE)))
    }

    pub(crate) fn push(&mut self, x: f32, mut out: impl FnMut(f32)) {
        self.0.put(x);
        while !self.0.needs_input() {
            out(self.0.take());
        }
    }
}

/// Modified Bessel function of the first kind, order 0 (for the Kaiser window).
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..64 {
        term *= (x / (2.0 * k as f64)).powi(2);
        sum += term;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn tone(hz: f64, rate: u32, n: usize) -> Vec<f32> {
        (0..n).map(|i| (0.5 * (TAU * hz * i as f64 / rate as f64).sin()) as f32).collect()
    }

    fn play(input: &[f32], rate: u32, n: usize) -> Vec<f32> {
        let mut p = Playback::new(rate).unwrap();
        let mut from = input.iter().copied();
        (0..n).map(|_| p.sample(|b| b.fill_with(|| from.next().unwrap_or(0.0)))).collect()
    }

    fn record(input: &[f32], rate: u32) -> Vec<f32> {
        let mut r = Recording::new(rate).unwrap();
        let mut out = Vec::new();
        input.iter().for_each(|&x| r.push(x, |y| out.push(y)));
        out
    }

    /// Level of `hz` in dB against a tone of 0.5, and of everything else.
    fn measure(x: &[f32], hz: f64, rate: u32) -> (f64, f64) {
        let x = &x[2000..2000 + rate as usize / 2]; // whole waves
        let n = x.len() as f64;
        let part = |f: fn(f64) -> f64| x.iter().enumerate().map(|(i, &v)| v as f64 * f(TAU * hz * i as f64 / rate as f64)).sum::<f64>() * 2.0 / n;
        let (s, c) = (part(f64::sin), part(f64::cos));
        let rest = x.iter().enumerate().map(|(i, &v)| {
            let w = TAU * hz * i as f64 / rate as f64;
            (v as f64 - s * w.sin() - c * w.cos()).powi(2)
        });
        let db = |a: f64| 20.0 * (a / 0.5).max(1e-9).log10();
        (db(s.hypot(c)), db((rest.sum::<f64>() / n * 2.0).sqrt()))
    }

    #[test]
    fn tones_keep_pitch_and_level_at_every_common_rate() {
        for rate in [44_100, 88_200, 96_000, 192_000, 32_000, 16_000] {
            for hz in [100.0, 1000.0, 5000.0] {
                let (level, rest) = measure(&play(&tone(hz, 48_000, 48_000), rate, rate as usize), hz, rate);
                assert!(level.abs() < 0.1 && rest < -70.0, "out {rate} Hz, {hz}: {level:.2} dB, rest {rest:.0}");
                let (level, rest) = measure(&record(&tone(hz, rate, rate as usize), rate), hz, 48_000);
                assert!(level.abs() < 0.1 && rest < -70.0, "in {rate} Hz, {hz}: {level:.2} dB, rest {rest:.0}");
            }
        }
    }

    #[test]
    fn what_a_slower_device_cannot_play_is_left_out() {
        let out = play(&tone(12_000.0, 48_000, 48_000), 16_000, 16_000);
        let peak = out[1000..15_000].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak < 0.001, "{peak}");
    }

    #[test]
    fn as_much_time_comes_out_as_goes_in() {
        assert!(record(&vec![0.0; 44_100], 44_100).len().abs_diff(48_000) <= 1);
        let mut used = 0;
        let mut p = Playback::new(44_100).unwrap();
        (0..44_100).for_each(|_| {
            p.sample(|b| used += b.len());
        });
        assert!(used.abs_diff(48_000) <= 64, "{used}");
        assert!(Playback::new(48_000).is_none() && Recording::new(48_000).is_none());
    }
}
