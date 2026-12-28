//! The two AIs behind the Mic Scan. Both run on this PC, on the scan's recording, and keep nothing.
//!
//! - The voice detector ([`voice_moments`], from RNNoise) tells the voice from typing, fans and the rest,
//!   so the scan measures the voice and not whatever was loud.
//! - The listener ([`tune`], DNSMOS P.835) was trained on people's ratings of speech recordings. Cast
//!   renders the user's own recording with several settings and keeps the ones it rates best. A setting
//!   that swallows words loses points, whatever the listener thinks of it.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

use nnnoiseless::DenoiseState;
use serde::{Deserialize, Serialize};

use crate::dnsmos::Dnsmos;
use crate::metrics::{downsample_48k_to_16k, integrated_lufs};
use crate::offline::Renderer;
use crate::scan::ScanReport;
use crate::{ChainParams, EngineKind, Intensity, Result, BLOCK_SIZE, SAMPLE_RATE};

/// The listener's model file.
pub const LISTENER_MODEL: &str = "DNSMOS_sig_bak_ovr.onnx";

/// Noise removal settings to try, dB (60 and up is "no limit").
const REDUCTIONS: [f32; 5] = [12.0, 20.0, 30.0, 45.0, 60.0];
/// Then the gate between words with the best of them, dB (0 = off).
const RANGES: [f32; 3] = [0.0, 6.0, 12.0];
/// Versions made in all.
pub const VERSIONS: usize = REDUCTIONS.len() + RANGES.len();
/// Seconds of the recording to work on: the part with the most voice.
const CLIP_SECS: usize = 12;
/// Loudness every version is judged at, so louder doesn't pass for better.
const JUDGE_LUFS: f32 = -26.0;
/// Points off (of 5) for each percent of the voice swallowed.
const LOST_COSTS: f32 = 0.04;
/// Points off for each step stronger: between equals, the gentler one.
const STRONGER_COSTS: f32 = 0.03;
/// A voice frame this much quieter than in the gentlest version was swallowed.
const LOST_DB: f32 = 12.0;
/// Voice counts from this far above the room.
const ABOVE_ROOM_DB: f32 = 6.0;

/// How sure the detector is that each 10 ms holds a voice, 0 to 1.
pub fn voice_moments(audio: &[f32]) -> Vec<f32> {
    let mut detector = DenoiseState::new();
    let (mut input, mut out) = ([0.0; BLOCK_SIZE], [0.0; BLOCK_SIZE]);
    let (frames, _) = audio.as_chunks::<BLOCK_SIZE>();
    frames
        .iter()
        .map(|f| {
            // RNNoise works on 16-bit-range floats.
            input.iter_mut().zip(f).for_each(|(i, s)| *i = s * 32768.0);
            detector.process_frame(&mut out, &input)
        })
        .collect()
}

/// Some steady noises pass for a voice. True when the detector hears one in `quiet`, where nobody talks:
/// then it can't be trusted in this room.
pub fn fooled(quiet: &[f32]) -> bool {
    let sure = voice_moments(quiet);
    sure.iter().filter(|&&p| p > 0.5).count() * 5 > sure.len()
}

/// What the listener made of the scan.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Listened {
    /// Its rating of the plain mic and of the settings it chose, 1 (bad) to 5 (excellent).
    pub before: f32,
    pub after: f32,
    /// Versions it compared.
    pub versions: usize,
    /// How much of the recording was voice, seconds.
    pub voice_secs: f32,
}

fn levels(x: &[f32]) -> Vec<f32> {
    x.as_chunks::<BLOCK_SIZE>().0.iter().map(|b| crate::idle::block_db(b)).collect()
}

/// The `CLIP_SECS` with the most voice.
fn best_part<'a>(audio: &'a [f32], voice: &[f32]) -> &'a [f32] {
    let len = CLIP_SECS * 100;
    if voice.len() <= len {
        return audio;
    }
    let sum = |at: usize| voice[at..at + len].iter().sum::<f32>();
    let at = (0..=voice.len() - len).step_by(50).max_by(|&a, &b| sum(a).total_cmp(&sum(b))).unwrap_or(0);
    &audio[at * BLOCK_SIZE..(at + len) * BLOCK_SIZE]
}

fn rate(listener: &Dnsmos, audio: &[f32]) -> Result<f32> {
    let gain = integrated_lufs(audio).map_or(1.0, |l| 10f32.powf((JUDGE_LUFS - l) / 20.0));
    let leveled: Vec<f32> = audio.iter().map(|s| s * gain).collect();
    let s = listener.score(&downsample_48k_to_16k(&leveled))?;
    // How it sounds overall, and how intact the voice is.
    Ok(s.ovrl + 0.5 * (s.sig - s.ovrl).min(0.0))
}

struct Version {
    rating: f32,
    levels: Vec<f32>,
}

/// Renders and rates every setting, a few at a time and behind everything else on the PC.
fn try_all(clip: &[f32], settings: &[ChainParams], models: &Path, listener: &Dnsmos, go: &(dyn Fn() -> bool + Sync), done: &(dyn Fn() + Sync)) -> Result<Vec<Version>> {
    let todo: Mutex<VecDeque<usize>> = Mutex::new((0..settings.len()).collect());
    let made: Mutex<Vec<Option<Version>>> = Mutex::new((0..settings.len()).map(|_| None).collect());
    let failed: Mutex<Option<String>> = Mutex::new(None);
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get() / 3).clamp(1, settings.len());
    let work = || {
        step_back();
        while let Some(i) = { let next = todo.lock().unwrap().pop_front(); next } {
            if !go() {
                return;
            }
            let one = || -> Result<Version> {
                let mut r = Renderer::new(EngineKind::DEFAULT, models, &settings[i])?;
                // The end of the clip is still inside the pipeline when it stops: push it out.
                let lag = (r.nominal_latency_ms() * SAMPLE_RATE as f32 / 1000.0).round() as usize;
                let mut input = clip.to_vec();
                input.resize(clip.len() + lag, 0.0);
                let out = r.process(&input);
                Ok(Version { rating: rate(listener, &out[lag..])?, levels: levels(&out[lag..]) })
            };
            match one() {
                Ok(v) => made.lock().unwrap()[i] = Some(v),
                Err(e) => *failed.lock().unwrap() = Some(e.to_string()),
            }
            done();
        }
    };
    std::thread::scope(|s| (0..workers).for_each(|_| _ = s.spawn(work)));
    if let Some(e) = failed.into_inner().unwrap() {
        return Err(e.into());
    }
    made.into_inner().unwrap().into_iter().collect::<Option<Vec<_>>>().ok_or_else(|| "stopped".into())
}

/// Below everything else: a game or a call in progress must not feel the scan.
fn step_back() {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    }
}

/// The best version's index. `voice`: which frames are voice (over 0.7); the first version is the gentlest.
fn choose(versions: &[Version], voice: &[f32]) -> usize {
    let gentle = &versions[0].levels;
    let spoken: Vec<usize> = (0..gentle.len().min(voice.len())).filter(|&i| voice[i] > 0.7).collect();
    // A setting may turn the whole voice up or down; that isn't losing it.
    let typical = |l: &[f32]| {
        let mut v: Vec<f32> = spoken.iter().map(|&i| l[i]).collect();
        v.sort_by(f32::total_cmp);
        v.get(v.len() * 3 / 4).copied().unwrap_or(0.0)
    };
    let score = |i: usize| {
        let v = &versions[i];
        let shift = typical(&v.levels) - typical(gentle);
        let lost = spoken.iter().filter(|&&f| v.levels[f] - shift < gentle[f] - LOST_DB).count();
        v.rating - LOST_COSTS * 100.0 * lost as f32 / spoken.len().max(1) as f32 - STRONGER_COSTS * i as f32
    };
    (0..versions.len()).max_by(|&a, &b| score(a).total_cmp(&score(b))).unwrap_or(0)
}

/// Let the listener fine-tune the scan's noise settings on the recording itself. `go`: false stops it
/// (`Ok(None)`); `progress` gets the versions done so far, up to [`VERSIONS`].
pub fn tune(
    report: &mut ScanReport,
    speech: &[f32],
    models: &Path,
    go: &(dyn Fn() -> bool + Sync),
    progress: &(dyn Fn(usize) + Sync),
) -> Result<Option<Listened>> {
    if !report.speech_found {
        return Ok(None);
    }
    let listener = Dnsmos::load(&models.join(LISTENER_MODEL))?;
    let voice = voice_moments(speech);
    let voice_secs = voice.iter().filter(|&&p| p > 0.5).count() as f32 / 100.0;
    let clip = best_part(speech, &voice);
    let mut voice = voice_moments(clip);
    // Whatever the detector thinks, the room itself is not a voice.
    let floor = report.noise_floor_dbfs + ABOVE_ROOM_DB;
    voice.iter_mut().zip(levels(clip)).filter(|(_, l)| *l < floor).for_each(|(p, _)| *p = 0.0);
    let before = rate(&listener, clip)?;

    let made = AtomicUsize::new(0);
    let done = || progress(made.fetch_add(1, Relaxed) + 1);
    progress(0);
    let mut p = report.params;
    p.intensity = Intensity::Balanced;
    let best = AtomicU32::new(0);
    for (values, set) in [
        (&REDUCTIONS[..], (|p, v| p.denoise.max_reduction_db = v) as fn(&mut ChainParams, f32)),
        (&RANGES[..], |p, v| {
            p.expander.enabled = v > 0.0;
            p.expander.range_db = v;
        }),
    ] {
        let settings: Vec<ChainParams> = values
            .iter()
            .map(|&v| {
                let mut p = p;
                set(&mut p, v);
                p
            })
            .collect();
        let versions = try_all(clip, &settings, models, &listener, go, &done);
        if !go() {
            return Ok(None);
        }
        let versions = versions?;
        let i = choose(&versions, &voice);
        p = settings[i];
        best.store(versions[i].rating.to_bits(), Relaxed);
    }
    report.params.denoise.max_reduction_db = p.denoise.max_reduction_db;
    report.params.expander = p.expander;
    report.actions.retain(|a| !a.starts_with("Set noise removal"));
    report.actions.push(format!(
        "Listened to {VERSIONS} versions of your voice and set noise removal to {}",
        if p.denoise.max_reduction_db >= 60.0 { "full".into() } else { format!("{:.0} dB", p.denoise.max_reduction_db) }
    ));
    let heard = Listened { before, after: f32::from_bits(best.load(Relaxed)), versions: VERSIONS, voice_secs };
    report.listened = Some(heard);
    Ok(Some(heard))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(rating: f32, levels: Vec<f32>) -> Version {
        Version { rating, levels }
    }

    #[test]
    fn swallowed_words_lose_to_a_slightly_lower_rating() {
        let voice = vec![1.0; 100];
        let whole = vec![-30.0; 100];
        let mut cut = whole.clone();
        cut[80..].fill(-80.0);
        assert_eq!(choose(&[version(3.0, whole.clone()), version(3.4, cut)], &voice), 0);
        assert_eq!(choose(&[version(3.0, whole.clone()), version(3.4, whole.clone())], &voice), 1);
        // Quieter overall is not swallowed, and between equals the gentler one wins.
        assert_eq!(choose(&[version(3.0, whole.clone()), version(3.4, vec![-50.0; 100])], &voice), 1);
        assert_eq!(choose(&[version(3.0, whole.clone()), version(3.0, whole)], &voice), 0);
    }

    #[test]
    fn works_on_the_part_with_the_most_voice() {
        let secs = CLIP_SECS + 6;
        let mut voice = vec![0.0; secs * 100];
        voice[600..].fill(1.0);
        let audio: Vec<f32> = (0..secs * 100 * BLOCK_SIZE).map(|i| i as f32).collect();
        let part = best_part(&audio, &voice);
        assert_eq!((part.len(), part[0]), (CLIP_SECS * 48_000, (600 * BLOCK_SIZE) as f32));
        assert_eq!(best_part(&audio[..4800], &voice[..10]).len(), 4800);
    }

    #[test]
    fn notices_a_noise_that_passes_for_a_voice() {
        let mut seed = 5u32;
        let hiss: Vec<f32> = (0..12 * 48_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed as f32 / u32::MAX as f32 - 0.5) * 0.02
            })
            .collect();
        assert!(fooled(&hiss));
        assert!(!fooled(&vec![0.0; 3 * 48_000]));
    }
}
