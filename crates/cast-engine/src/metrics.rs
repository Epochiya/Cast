//! Objective measurements for the benchmark. All work on 48 kHz mono `f32` unless noted.

use rustfft::num_complex::Complex32;
use rustfft::FftPlanner;

use crate::dsp::Biquad;
use crate::SAMPLE_RATE;

const FS: f32 = SAMPLE_RATE as f32;

/// Integrated loudness (ITU-R BS.1770-4: K-weighting, 400 ms blocks with 75% overlap,
/// -70 LUFS absolute gate, -10 LU relative gate). `None` if everything is below the gates.
pub fn integrated_lufs(x: &[f32]) -> Option<f32> {
    let [mut s1, mut s2] = Biquad::k_weighting();
    let k: Vec<f32> = x.iter().map(|&v| s2.process(s1.process(v))).collect();
    let block = (0.4 * FS) as usize;
    let hop = (0.1 * FS) as usize;
    if k.len() < block {
        return None;
    }
    let powers: Vec<f64> = (0..=(k.len() - block) / hop)
        .map(|i| k[i * hop..i * hop + block].iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / block as f64)
        .collect();
    let lufs = |p: f64| -0.691 + 10.0 * p.max(1e-20).log10();
    let mean = |ps: &[f64]| ps.iter().sum::<f64>() / ps.len().max(1) as f64;

    let above_abs: Vec<f64> = powers.iter().copied().filter(|&p| lufs(p) > -70.0).collect();
    if above_abs.is_empty() {
        return None;
    }
    let relative_gate = lufs(mean(&above_abs)) - 10.0;
    let gated: Vec<f64> = above_abs.into_iter().filter(|&p| lufs(p) > relative_gate).collect();
    Some(lufs(mean(&gated)) as f32)
}

/// True peak in dBTP: the highest point of the waveform after 4x oversampling.
pub fn true_peak_dbtp(x: &[f32]) -> f32 {
    const HALF: isize = 8;
    let mut peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    for i in 0..x.len() as isize {
        for p in 1..4 {
            let frac = p as f32 / 4.0;
            let mut v = 0.0;
            for k in -HALF + 1..=HALF {
                let j = i + k;
                if j < 0 || j >= x.len() as isize {
                    continue;
                }
                let u = k as f32 - frac;
                v += x[j as usize] * windowed_sinc(u, HALF as f32 + 0.5);
            }
            peak = peak.max(v.abs());
        }
    }
    20.0 * peak.max(1e-9).log10()
}

fn windowed_sinc(u: f32, half_width: f32) -> f32 {
    use std::f32::consts::PI;
    if u.abs() >= half_width {
        return 0.0;
    }
    let sinc = if u.abs() < 1e-6 { 1.0 } else { (PI * u).sin() / (PI * u) };
    sinc * (0.5 + 0.5 * (PI * u / half_width).cos())
}

/// How many samples `processed` lags `reference` (0..=max_lag), by FFT cross-correlation.
pub fn estimate_delay(reference: &[f32], processed: &[f32], max_lag: usize) -> usize {
    let n = reference.len().min(processed.len());
    if n == 0 {
        return 0;
    }
    let size = (2 * n).next_power_of_two();
    let mut planner = FftPlanner::<f32>::new();
    let fwd = planner.plan_fft_forward(size);
    let inv = planner.plan_fft_inverse(size);
    let pad = |s: &[f32]| {
        let mut v: Vec<Complex32> = s[..n].iter().map(|&r| Complex32::new(r, 0.0)).collect();
        v.resize(size, Complex32::new(0.0, 0.0));
        v
    };
    let mut a = pad(reference);
    let mut b = pad(processed);
    fwd.process(&mut a);
    fwd.process(&mut b);
    // corr[lag] = sum_t processed[t] * reference[t - lag]
    let mut c: Vec<Complex32> = b.iter().zip(a.iter()).map(|(pb, pa)| pb * pa.conj()).collect();
    inv.process(&mut c);
    (0..=max_lag.min(n - 1)).max_by(|&i, &j| c[i].re.total_cmp(&c[j].re)).unwrap_or(0)
}

/// Scale-invariant signal-to-distortion ratio in dB (higher is better). Inputs must be aligned.
pub fn si_sdr(reference: &[f32], estimate: &[f32]) -> f32 {
    let n = reference.len().min(estimate.len());
    let mean = |s: &[f32]| s[..n].iter().map(|&v| v as f64).sum::<f64>() / n.max(1) as f64;
    let (mr, me) = (mean(reference), mean(estimate));
    let r: Vec<f64> = reference[..n].iter().map(|&v| v as f64 - mr).collect();
    let e: Vec<f64> = estimate[..n].iter().map(|&v| v as f64 - me).collect();
    let rr: f64 = r.iter().map(|v| v * v).sum();
    let alpha = r.iter().zip(&e).map(|(a, b)| a * b).sum::<f64>() / rr.max(1e-20);
    let (mut target, mut noise) = (0.0f64, 0.0f64);
    for (a, b) in r.iter().zip(&e) {
        let t = alpha * a;
        target += t * t;
        noise += (b - t) * (b - t);
    }
    (10.0 * (target / noise.max(1e-20)).log10()) as f32
}

/// Low-pass FIR for 3x rate changes (cutoff just under 8 kHz at 48 kHz).
fn third_band_filter() -> Vec<f32> {
    const TAPS: isize = 97;
    let c = TAPS / 2;
    let cutoff = 7600.0 / FS; // cycles per sample
    let mut h: Vec<f32> = (0..TAPS)
        .map(|i| {
            let u = (i - c) as f32;
            let sinc = if u == 0.0 { 2.0 * cutoff } else { (2.0 * std::f32::consts::PI * cutoff * u).sin() / (std::f32::consts::PI * u) };
            let w = 0.42 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (TAPS - 1) as f32).cos()
                + 0.08 * (4.0 * std::f32::consts::PI * i as f32 / (TAPS - 1) as f32).cos();
            sinc * w
        })
        .collect();
    let sum: f32 = h.iter().sum();
    h.iter_mut().for_each(|v| *v /= sum);
    h
}

fn convolve_centered(x: &[f32], h: &[f32]) -> Vec<f32> {
    let c = (h.len() / 2) as isize;
    (0..x.len() as isize)
        .map(|i| {
            h.iter()
                .enumerate()
                .map(|(k, &hk)| {
                    let j = i + c - k as isize;
                    if j >= 0 && (j as usize) < x.len() {
                        x[j as usize] * hk
                    } else {
                        0.0
                    }
                })
                .sum()
        })
        .collect()
}

/// 48 kHz -> 16 kHz (filter, keep every third sample).
pub fn downsample_48k_to_16k(x: &[f32]) -> Vec<f32> {
    convolve_centered(x, &third_band_filter()).into_iter().step_by(3).collect()
}

/// 16 kHz -> 48 kHz (zero-stuff, filter, make up the 3x gain).
pub fn upsample_16k_to_48k(x: &[f32]) -> Vec<f32> {
    let mut stuffed = vec![0.0f32; x.len() * 3];
    for (i, &v) in x.iter().enumerate() {
        stuffed[i * 3] = v * 3.0;
    }
    convolve_centered(&stuffed, &third_band_filter())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn sine(hz: f32, amp: f32, secs: f32, fs: f32) -> Vec<f32> {
        (0..(secs * fs) as usize).map(|i| amp * (2.0 * PI * hz * i as f32 / fs).sin()).collect()
    }

    #[test]
    fn loudness_of_a_reference_tone() {
        // BS.1770: a 1 kHz sine at 0 dBFS peak reads -3.01 LUFS.
        let l = integrated_lufs(&sine(1000.0, 1.0, 5.0, FS)).unwrap();
        assert!((l + 3.01).abs() < 0.1, "{l}");
        let l = integrated_lufs(&sine(1000.0, 0.1, 5.0, FS)).unwrap();
        assert!((l + 23.01).abs() < 0.1, "{l}");
        assert!(integrated_lufs(&vec![0.0; 48_000]).is_none());
    }

    #[test]
    fn loudness_gates_out_silence() {
        let mut x = sine(1000.0, 0.1, 5.0, FS);
        x.extend(vec![0.0; 48_000 * 10]);
        let l = integrated_lufs(&x).unwrap();
        assert!((l + 23.01).abs() < 0.3, "silence must not pull loudness down: {l}");
    }

    #[test]
    fn true_peak_finds_intersample_peaks() {
        // fs/4 sine at 45 degrees: every sample is 0.707 of the real peak.
        let x: Vec<f32> = (0..4800).map(|i| (2.0 * PI * 12_000.0 * i as f32 / FS + PI / 4.0).sin()).collect();
        let sample_peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(sample_peak < 0.72);
        assert!(true_peak_dbtp(&x).abs() < 0.3, "{}", true_peak_dbtp(&x));
    }

    #[test]
    fn delay_is_found_exactly() {
        let mut seed = 7u32;
        let reference: Vec<f32> = (0..48_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                seed as f32 / u32::MAX as f32 - 0.5
            })
            .collect();
        let mut delayed = vec![0.0f32; 1234];
        delayed.extend_from_slice(&reference[..48_000 - 1234]);
        assert_eq!(estimate_delay(&reference, &delayed, 4800), 1234);
    }

    #[test]
    fn si_sdr_behaves() {
        let s = sine(300.0, 0.5, 1.0, FS);
        assert!(si_sdr(&s, &s) > 100.0);
        let scaled: Vec<f32> = s.iter().map(|v| v * 0.3).collect();
        assert!(si_sdr(&s, &scaled) > 100.0, "scale does not matter");
        let mut seed = 3u32;
        let noisy: Vec<f32> = s
            .iter()
            .map(|v| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                v + 0.05 * (seed as f32 / u32::MAX as f32 - 0.5)
            })
            .collect();
        let sdr = si_sdr(&s, &noisy);
        assert!(sdr > 20.0 && sdr < 40.0, "{sdr}");
    }

    #[test]
    fn resampling_round_trip_keeps_speech_band() {
        let x = sine(1000.0, 0.5, 1.0, FS);
        let down = downsample_48k_to_16k(&x);
        assert_eq!(down.len(), 16_000);
        let peak_down = down[1000..15_000].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((peak_down - 0.5).abs() < 0.01);
        let up = upsample_16k_to_48k(&down);
        let peak_up = up[3000..45_000].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((peak_up - 0.5).abs() < 0.02, "{peak_up}");
        // 12 kHz cannot exist at 16 kHz: the filter must remove it, not alias it.
        let hi = downsample_48k_to_16k(&sine(12_000.0, 0.5, 1.0, FS));
        assert!(hi[1000..15_000].iter().all(|v| v.abs() < 0.01));
    }
}
