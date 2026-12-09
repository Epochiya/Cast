//! Streaming 48 <-> 16 kHz conversion, one 10 ms block at a time, for the 16 kHz models on the
//! AI thread. (`metrics` has whole-buffer versions for offline scoring only.)
//!
//! Both directions use the same linear-phase low-pass: a 145-tap Kaiser-windowed sinc at 48 kHz,
//! cut at 7.2 kHz (flat to ~6.4 kHz, over 70 dB down from 8 kHz, the 16 kHz Nyquist). Each
//! conversion delays by half the filter, 72 samples at 48 kHz (1.5 ms; exactly 24 at 16 kHz), so
//! down and back up costs 3 ms. Fixed-size buffers: nothing allocates per block.

use crate::BLOCK_SIZE;

/// 48 kHz / 16 kHz.
pub const RATIO: usize = 3;
/// One 10 ms block at 16 kHz.
pub const BLOCK_16K: usize = BLOCK_SIZE / RATIO;
const TAPS: usize = 145;
/// Delay of one conversion, in 48 kHz samples: half the filter.
pub const DELAY_48K: usize = (TAPS - 1) / 2;
const HALF: usize = DELAY_48K;
/// Down to 16 kHz and back up, in 48 kHz samples (3 ms).
pub const ROUND_TRIP_48K: usize = 2 * HALF;
const CUTOFF_HZ: f64 = 7200.0;
const KAISER_BETA: f64 = 7.0;
/// 16 kHz samples of history the upsampler needs.
const UP_HISTORY: usize = (TAPS - 1) / RATIO;

const _: () = assert!(BLOCK_SIZE % RATIO == 0 && (TAPS - 1) % (2 * RATIO) == 0);

/// Modified Bessel function of the first kind, order 0 (for the Kaiser window).
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..64 {
        let t = x / (2.0 * k as f64);
        term *= t * t;
        sum += term;
        if term < 1e-12 * sum {
            break;
        }
    }
    sum
}

/// The shared low-pass, unity gain at DC.
fn lowpass() -> [f32; TAPS] {
    let fc = CUTOFF_HZ / crate::SAMPLE_RATE as f64;
    let norm = bessel_i0(KAISER_BETA);
    let mut h = [0.0f64; TAPS];
    for (k, v) in h.iter_mut().enumerate() {
        let t = k as f64 - HALF as f64;
        let sinc = if t == 0.0 {
            2.0 * fc
        } else {
            (2.0 * std::f64::consts::PI * fc * t).sin() / (std::f64::consts::PI * t)
        };
        let r = t / HALF as f64;
        *v = sinc * bessel_i0(KAISER_BETA * (1.0 - r * r).max(0.0).sqrt()) / norm;
    }
    let sum: f64 = h.iter().sum();
    h.map(|v| (v / sum) as f32)
}

/// 48 kHz -> 16 kHz: low-pass, keep every third sample.
pub struct Downsampler {
    h: [f32; TAPS],
    /// The last `TAPS - 1` input samples, then the current block.
    buf: [f32; TAPS - 1 + BLOCK_SIZE],
}

impl Default for Downsampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Downsampler {
    pub fn new() -> Self {
        Self { h: lowpass(), buf: [0.0; TAPS - 1 + BLOCK_SIZE] }
    }

    pub fn process(&mut self, input: &[f32; BLOCK_SIZE], out: &mut [f32; BLOCK_16K]) {
        self.buf[TAPS - 1..].copy_from_slice(input);
        for (m, y) in out.iter_mut().enumerate() {
            let start = RATIO * m;
            let window = &self.buf[start..start + TAPS];
            // y[m] = sum_k h[k] x[3m - k]; the window holds x[3m - TAPS + 1 ..= 3m].
            *y = self.h.iter().zip(window.iter().rev()).map(|(h, x)| h * x).sum();
        }
        self.buf.copy_within(BLOCK_SIZE.., 0);
    }
}

/// 16 kHz -> 48 kHz: put two zeros after each sample, low-pass (times 3 to keep the level).
pub struct Upsampler {
    h: [f32; TAPS],
    /// The last `UP_HISTORY` input samples, then the current block.
    buf: [f32; UP_HISTORY + BLOCK_16K],
}

impl Default for Upsampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Upsampler {
    pub fn new() -> Self {
        Self { h: lowpass().map(|v| v * RATIO as f32), buf: [0.0; UP_HISTORY + BLOCK_16K] }
    }

    pub fn process(&mut self, input: &[f32; BLOCK_16K], out: &mut [f32; BLOCK_SIZE]) {
        self.buf[UP_HISTORY..].copy_from_slice(input);
        for (n, y) in out.iter_mut().enumerate() {
            // Only taps k = n (mod 3) meet a real sample: 16 kHz sample i sits at 48 kHz index 3i,
            // so tap k reads i = (n - k) / 3, stored at buf[i + UP_HISTORY].
            *y = (n % RATIO..TAPS)
                .step_by(RATIO)
                .map(|k| self.h[k] * self.buf[(n + RATIO * UP_HISTORY - k) / RATIO])
                .sum();
        }
        self.buf.copy_within(BLOCK_16K.., 0);
    }
}

/// Fixed delay, one sample at a time.
pub struct DelayLine {
    buf: Vec<f32>,
    pos: usize,
}

impl DelayLine {
    pub fn new(samples: usize) -> Self {
        Self { buf: vec![0.0; samples], pos: 0 }
    }

    /// Push one sample, get the one from `samples` ago.
    pub fn push(&mut self, x: f32) -> f32 {
        let Some(slot) = self.buf.get_mut(self.pos) else { return x };
        let y = std::mem::replace(slot, x);
        self.pos = (self.pos + 1) % self.buf.len();
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn sine(hz: f32, fs: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| 0.5 * (2.0 * PI * hz * i as f32 / fs).sin()).collect()
    }

    fn down_all(x: &[f32]) -> Vec<f32> {
        let mut d = Downsampler::new();
        let mut out = Vec::new();
        let mut y = [0.0; BLOCK_16K];
        for c in x.chunks_exact(BLOCK_SIZE) {
            d.process(c.try_into().unwrap(), &mut y);
            out.extend_from_slice(&y);
        }
        out
    }

    fn up_all(x: &[f32]) -> Vec<f32> {
        let mut u = Upsampler::new();
        let mut out = Vec::new();
        let mut y = [0.0; BLOCK_SIZE];
        for c in x.chunks_exact(BLOCK_16K) {
            u.process(c.try_into().unwrap(), &mut y);
            out.extend_from_slice(&y);
        }
        out
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn filter_is_flat_in_the_speech_band_and_rejects_above_8k() {
        let h = lowpass();
        let gain_db = |hz: f64| {
            let w = 2.0 * std::f64::consts::PI * hz / 48_000.0;
            let (re, im) = h.iter().enumerate().fold((0.0, 0.0), |(re, im), (k, &v)| {
                (re + v as f64 * (w * k as f64).cos(), im - v as f64 * (w * k as f64).sin())
            });
            20.0 * (re * re + im * im).sqrt().log10()
        };
        for hz in [100.0, 1000.0, 3000.0, 6000.0] {
            assert!(gain_db(hz).abs() < 0.1, "{hz} Hz: {:.2} dB", gain_db(hz));
        }
        for hz in [8000.0, 9000.0, 12_000.0, 20_000.0] {
            assert!(gain_db(hz) < -60.0, "{hz} Hz: {:.1} dB", gain_db(hz));
        }
    }

    #[test]
    fn down_keeps_speech_with_a_fixed_delay() {
        // 1 kHz at 48 kHz in; the 16 kHz output is the same tone, 24 samples late.
        let x = sine(1000.0, 48_000.0, 48_000);
        let y = down_all(&x);
        assert_eq!(y.len(), 16_000);
        let want = sine(1000.0, 16_000.0, 16_000);
        let d = DELAY_48K / RATIO;
        let err = y[d + 200..].iter().zip(&want[200..]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 1e-3, "max error {err}");
    }

    #[test]
    fn down_removes_what_16k_cannot_hold() {
        // 12 kHz would alias to 4 kHz at 16 kHz: it must be filtered out instead.
        let y = down_all(&sine(12_000.0, 48_000.0, 48_000));
        let level = 20.0 * (rms(&y[1000..]) / (0.5 / 2f32.sqrt())).log10();
        assert!(level < -60.0, "12 kHz leaked through at {level:.1} dB");
    }

    #[test]
    fn round_trip_is_a_pure_delay_for_speech() {
        for hz in [200.0, 1000.0, 3500.0, 6000.0] {
            let x = sine(hz, 48_000.0, 48_000);
            let y = up_all(&down_all(&x));
            assert_eq!(y.len(), x.len());
            let err = y[ROUND_TRIP_48K + 1000..]
                .iter()
                .zip(&x[1000..])
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(err < 0.01, "{hz} Hz: max error {err}");
        }
    }

    #[test]
    fn up_puts_no_images_above_8k() {
        // A 5 kHz tone at 16 kHz images to 11 and 21 kHz when upsampled badly.
        let y = up_all(&sine(5000.0, 16_000.0, 16_000));
        let want = sine(5000.0, 48_000.0, 48_000);
        let err: Vec<f32> = y[DELAY_48K + 1000..].iter().zip(&want[1000..]).map(|(a, b)| a - b).collect();
        let level = 20.0 * (rms(&err) / rms(&want)).log10();
        assert!(level < -50.0, "images/error at {level:.1} dB");
    }

    #[test]
    fn delay_line_delays_and_zero_is_passthrough() {
        let mut d = DelayLine::new(3);
        let out: Vec<f32> = (1..=6).map(|i| d.push(i as f32)).collect();
        assert_eq!(out, [0.0, 0.0, 0.0, 1.0, 2.0, 3.0]);
        let mut z = DelayLine::new(0);
        assert_eq!(z.push(5.0), 5.0);
    }
}
