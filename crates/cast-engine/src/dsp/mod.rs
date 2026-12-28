//! DSP building blocks and the processing chain. Everything here is allocation-free after
//! construction and safe to run on the audio threads.

pub mod chain;
pub mod params;
mod stages;

use crate::SAMPLE_RATE;

pub(crate) const FS: f32 = SAMPLE_RATE as f32;

pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn gain_to_db(g: f32) -> f32 {
    20.0 * g.max(1e-9).log10()
}

/// Loudest sample let into the chain (+36 dBFS): far above any real signal, far below overflow.
const MAX_SAMPLE: f32 = 64.0;

/// Make a block safe for stages that keep state: a NaN or infinite sample (a bad driver or model)
/// becomes silence. Inside a filter or a running average it would stay for good.
pub(crate) fn sanitize(block: &mut [f32]) {
    for s in block {
        *s = if s.is_finite() { s.clamp(-MAX_SAMPLE, MAX_SAMPLE) } else { 0.0 };
    }
}

/// One-pole coefficient for a time constant in ms (0 = instant).
pub(crate) fn time_coef(ms: f32) -> f32 {
    if ms <= 0.0 {
        0.0
    } else {
        (-1.0 / (ms * 0.001 * FS)).exp()
    }
}

/// Gain change in dB (<= 0) of a soft-knee downward compressor at input level `level_db`.
pub(crate) fn compress_gain_db(level_db: f32, threshold_db: f32, ratio: f32, knee_db: f32) -> f32 {
    let over = level_db - threshold_db;
    let slope = 1.0 / ratio.max(1.0) - 1.0;
    if knee_db > 0.0 && over.abs() <= knee_db / 2.0 {
        slope * (over + knee_db / 2.0).powi(2) / (2.0 * knee_db)
    } else if over > 0.0 {
        slope * over
    } else {
        0.0
    }
}

/// RBJ-cookbook biquad, transposed direct form II, f64 state (stable at low frequencies).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Default for Biquad {
    fn default() -> Self {
        Self::identity()
    }
}

impl Biquad {
    pub fn identity() -> Self {
        Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, z1: 0.0, z2: 0.0 }
    }

    fn from_raw(b: [f64; 3], a: [f64; 3]) -> Self {
        Self { b0: b[0] / a[0], b1: b[1] / a[0], b2: b[2] / a[0], a1: a[1] / a[0], a2: a[2] / a[0], z1: 0.0, z2: 0.0 }
    }

    fn w0(hz: f32) -> (f64, f64) {
        let hz = (hz as f64).clamp(1.0, FS as f64 * 0.49);
        let w = 2.0 * std::f64::consts::PI * hz / FS as f64;
        (w.cos(), w.sin())
    }

    pub fn lowpass(hz: f32, q: f32) -> Self {
        let (c, s) = Self::w0(hz);
        let alpha = s / (2.0 * q as f64);
        Self::from_raw([(1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0], [1.0 + alpha, -2.0 * c, 1.0 - alpha])
    }

    pub fn highpass(hz: f32, q: f32) -> Self {
        let (c, s) = Self::w0(hz);
        let alpha = s / (2.0 * q as f64);
        Self::from_raw([(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0], [1.0 + alpha, -2.0 * c, 1.0 - alpha])
    }

    pub fn notch(hz: f32, q: f32) -> Self {
        let (c, s) = Self::w0(hz);
        let alpha = s / (2.0 * q as f64);
        Self::from_raw([1.0, -2.0 * c, 1.0], [1.0 + alpha, -2.0 * c, 1.0 - alpha])
    }

    pub fn peaking(hz: f32, q: f32, db: f32) -> Self {
        let (c, s) = Self::w0(hz);
        let alpha = s / (2.0 * q as f64);
        let a = 10f64.powf(db as f64 / 40.0);
        Self::from_raw([1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a], [1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a])
    }

    pub fn low_shelf(hz: f32, db: f32) -> Self {
        let (c, s) = Self::w0(hz);
        let a = 10f64.powf(db as f64 / 40.0);
        let alpha = s / 2.0 * std::f64::consts::SQRT_2;
        let k = 2.0 * a.sqrt() * alpha;
        Self::from_raw(
            [a * ((a + 1.0) - (a - 1.0) * c + k), 2.0 * a * ((a - 1.0) - (a + 1.0) * c), a * ((a + 1.0) - (a - 1.0) * c - k)],
            [(a + 1.0) + (a - 1.0) * c + k, -2.0 * ((a - 1.0) + (a + 1.0) * c), (a + 1.0) + (a - 1.0) * c - k],
        )
    }

    pub fn high_shelf(hz: f32, db: f32) -> Self {
        let (c, s) = Self::w0(hz);
        let a = 10f64.powf(db as f64 / 40.0);
        let alpha = s / 2.0 * std::f64::consts::SQRT_2;
        let k = 2.0 * a.sqrt() * alpha;
        Self::from_raw(
            [a * ((a + 1.0) + (a - 1.0) * c + k), -2.0 * a * ((a - 1.0) + (a + 1.0) * c), a * ((a + 1.0) + (a - 1.0) * c - k)],
            [(a + 1.0) - (a - 1.0) * c + k, 2.0 * ((a - 1.0) - (a + 1.0) * c), (a + 1.0) - (a - 1.0) * c - k],
        )
    }

    /// ITU-R BS.1770 K-weighting at 48 kHz, stage 1 (high shelf) and stage 2 (high-pass).
    pub fn k_weighting() -> [Self; 2] {
        [
            Self::from_raw(
                [1.535_124_859_586_97, -2.691_696_189_406_38, 1.198_392_810_852_85],
                [1.0, -1.690_659_293_182_41, 0.732_480_774_215_85],
            ),
            Self::from_raw([1.0, -2.0, 1.0], [1.0, -1.990_047_454_833_98, 0.990_072_250_366_21]),
        ]
    }

    /// Take new coefficients but keep the filter state (no click on parameter changes).
    pub fn retune(&mut self, other: Self) {
        self.b0 = other.b0;
        self.b1 = other.b1;
        self.b2 = other.b2;
        self.a1 = other.a1;
        self.a2 = other.a2;
    }

    /// Forget past input (a filter switched back on must not play what it held when it went off).
    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let x = x as f64;
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y as f32
    }

    /// Magnitude response in dB at `hz` (for tests and the UI later).
    #[allow(dead_code)]
    pub fn response_db(&self, hz: f32) -> f32 {
        let w = 2.0 * std::f64::consts::PI * hz as f64 / FS as f64;
        let (c1, s1, c2, s2) = (w.cos(), -w.sin(), (2.0 * w).cos(), -(2.0 * w).sin());
        let num = ((self.b0 + self.b1 * c1 + self.b2 * c2).powi(2) + (self.b1 * s1 + self.b2 * s2).powi(2)).sqrt();
        let den = ((1.0 + self.a1 * c1 + self.a2 * c2).powi(2) + (self.a1 * s1 + self.a2 * s2).powi(2)).sqrt();
        (20.0 * (num / den).log10()) as f32
    }
}

/// Attack/release envelope follower.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Follower {
    attack: f32,
    release: f32,
    pub value: f32,
}

impl Follower {
    pub fn new(attack_ms: f32, release_ms: f32) -> Self {
        Self { attack: time_coef(attack_ms), release: time_coef(release_ms), value: 0.0 }
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let c = if x > self.value { self.attack } else { self.release };
        self.value = x + c * (self.value - x);
        self.value
    }
}

/// A value that glides toward its target (no zipper noise on knob changes).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Smoothed {
    current: f32,
    pub target: f32,
    coef: f32,
}

impl Smoothed {
    pub fn new(value: f32, ms: f32) -> Self {
        Self { current: value, target: value, coef: time_coef(ms) }
    }

    #[inline]
    pub fn next(&mut self) -> f32 {
        self.current = self.target + self.coef * (self.current - self.target);
        self.current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_gain_db(f: &mut Biquad, hz: f32) -> f32 {
        let n = 48_000;
        let (mut e_in, mut e_out) = (0.0f64, 0.0f64);
        for i in 0..n {
            let x = (2.0 * std::f32::consts::PI * hz * i as f32 / FS).sin();
            let y = f.process(x);
            if i > n / 2 {
                e_in += (x * x) as f64;
                e_out += (y * y) as f64;
            }
        }
        (10.0 * (e_out / e_in).log10()) as f32
    }

    #[test]
    fn filters_have_the_designed_response() {
        let hp = Biquad::highpass(80.0, std::f32::consts::FRAC_1_SQRT_2);
        assert!((hp.response_db(80.0) + 3.01).abs() < 0.1);
        assert!(hp.response_db(1000.0).abs() < 0.1);
        assert!(hp.response_db(20.0) < -20.0);

        assert!((Biquad::peaking(1000.0, 1.0, 6.0).response_db(1000.0) - 6.0).abs() < 0.05);
        assert!((Biquad::low_shelf(150.0, 4.0).response_db(30.0) - 4.0).abs() < 0.2);
        assert!((Biquad::high_shelf(8000.0, -3.0).response_db(20_000.0) + 3.0).abs() < 0.3);
        assert!(Biquad::notch(50.0, 30.0).response_db(50.0) < -60.0);
        assert!(Biquad::notch(50.0, 30.0).response_db(200.0).abs() < 0.1);

        let mut lp = Biquad::lowpass(1000.0, std::f32::consts::FRAC_1_SQRT_2);
        assert!(sine_gain_db(&mut lp, 8000.0) < -30.0);
    }

    #[test]
    fn k_weighting_matches_bs1770() {
        // K-weighting is ~+4 dB at high frequencies and rolls off below ~60 Hz.
        let [s1, s2] = Biquad::k_weighting();
        let at = |hz| s1.response_db(hz) + s2.response_db(hz);
        assert!(at(1000.0).abs() < 1.0);
        assert!((at(10_000.0) - 4.0).abs() < 0.5);
        assert!(at(20.0) < -8.0);
    }

    #[test]
    fn soft_knee_compressor_curve() {
        assert_eq!(compress_gain_db(-40.0, -20.0, 4.0, 6.0), 0.0);
        assert!((compress_gain_db(0.0, -20.0, 4.0, 6.0) + 15.0).abs() < 1e-4);
        // Continuous at the knee edges.
        let edge = compress_gain_db(-17.0, -20.0, 4.0, 6.0);
        assert!((edge - 3.0 * (0.25 - 1.0)).abs() < 1e-4);
    }
}
