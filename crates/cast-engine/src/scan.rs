//! Mic Scan: ~8 s of room silence plus ~18 s of reading aloud -> what is wrong, grades, tips,
//! and a tuned preset. Pure analysis on raw 48 kHz mono audio (no devices), so it is testable
//! and runs the same on a live capture or a WAV file.
//!
//! The thresholds below are engineering judgment, not a standard. They are meant to be tuned
//! with `cast bench` as more real clips come in.

use rustfft::num_complex::Complex32;
use rustfft::FftPlanner;
use serde::{Deserialize, Serialize};

use crate::dsp::params::{ChainParams, Hum, Room};
use crate::metrics::integrated_lufs;
use crate::SAMPLE_RATE;

const FS: f32 = SAMPLE_RATE as f32;
/// 10 ms analysis frames.
const FRAME: usize = 480;

/// Seconds of silence and of reading the guided scan asks for.
pub const SILENCE_SECS: f32 = 8.0;
pub const SPEECH_SECS: f32 = 18.0;

/// Text to read during the scan: varied vowels, plenty of s/sh and p/b sounds.
pub const SCAN_SCRIPT: &str = "Sunny mornings start slowly here. I pour a big cup of black coffee, \
open the window, and listen to the busy street below. Six small birds sit on the fence, \
puffing up their feathers. Peter keeps promising to fix the squeaky back porch step, but \
so far it's still squeaking. Honestly, that's fine by me.";

/// Speech peak level the input gain aims for (stage 1 of the spec).
const TARGET_PEAK_DBFS: f32 = -12.0;
/// Below this the mic is sending exact zeros (muted), not a real room.
const DIGITAL_SILENCE_DBFS: f32 = -120.0;
/// Background to assume for a mic with a noise gate, which sends exact zeros between words: about
/// what 16-bit audio can hold.
const GATED_FLOOR_DBFS: f32 = -100.0;
/// A background above this can drown the voice.
const LOUD_ROOM_DBFS: f32 = -50.0;

/// Voice this far above the background or more: clean enough to judge tone and room.
const CLEAN_SNR_DB: f32 = 20.0;

fn snr_ok(snr: f32) -> bool {
    snr >= CLEAN_SNR_DB
}

/// A 10 ms frame counts as talking when it is this far above the noise floor.
const SPEECH_ABOVE_FLOOR_DB: f32 = 10.0;
/// Fewer talking frames than this (2 s) and the scan can't judge the voice.
const MIN_SPEECH_FRAMES: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoiseKind {
    /// Barely any background noise.
    Quiet,
    /// Steady noise: fan, AC, computer hum.
    Steady,
    /// Bursts: keyboard, clicks, voices.
    Bursty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Grade {
    A,
    B,
    C,
    D,
    F,
}

impl Grade {
    fn points(self) -> f32 {
        match self {
            Grade::A => 4.0,
            Grade::B => 3.0,
            Grade::C => 2.0,
            Grade::D => 1.0,
            Grade::F => 0.0,
        }
    }
    fn from_points(p: f32) -> Grade {
        match p {
            p if p >= 3.5 => Grade::A,
            p if p >= 2.5 => Grade::B,
            p if p >= 1.5 => Grade::C,
            p if p >= 0.5 => Grade::D,
            _ => Grade::F,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Grades {
    pub noise: Grade,
    /// None when there was not enough clean speech to hear the room.
    pub room: Option<Grade>,
    /// None when the take was too noisy to judge tone.
    pub tone: Option<Grade>,
    pub level: Grade,
    pub mic: Grade,
    pub overall: Grade,
}

/// Measured tone of the voice vs. the reference speech curve, in dB (+ = too much).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ToneDeviation {
    pub boom: f32,
    pub mud: f32,
    pub boxy: f32,
    pub harsh: f32,
    pub air: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanReport {
    pub noise_floor_dbfs: f32,
    pub noise_kind: NoiseKind,
    /// Mains frequency if hum was found.
    pub hum_hz: Option<f32>,
    pub rumble: bool,
    /// Highest frequency the voice reaches before falling off.
    pub bandwidth_hz: f32,
    pub band_limited: bool,
    /// Typical speech peak (95th percentile of 10 ms peaks), before any gain.
    pub speech_peak_dbfs: f32,
    pub speech_lufs: Option<f32>,
    /// Speech level above the noise floor.
    pub snr_db: f32,
    pub clipping: bool,
    /// None when the take was too noisy to judge tone (see `CLEAN_SNR_DB`).
    pub tone: Option<ToneDeviation>,
    /// Typical sibilance band peak (5.5-10 kHz), before any gain.
    pub sibilance_dbfs: f32,
    pub plosives_per_min: f32,
    /// Estimated reverb time from how fast the room dies away after words, seconds.
    pub reverb_s: Option<f32>,
    pub mic_guess: String,
    /// False when the scan heard too little speech to judge the voice; then `grades` is None,
    /// `params` is the base preset unchanged, and `tips` says what to do.
    pub speech_found: bool,
    pub grades: Option<Grades>,
    /// "What Cast did", in plain words.
    pub actions: Vec<String>,
    /// Physical fixes software cannot do.
    pub tips: Vec<String>,
    /// The tuned preset.
    pub params: ChainParams,
    /// The AI listener's verdict, once it has fine-tuned `params` (see `listen.rs`).
    #[serde(default)]
    pub listened: Option<crate::listen::Listened>,
}

// ---------- spectra ----------

/// Averaged power spectrum (Welch, Hann window, 50% overlap) of `frames` (start indices).
struct Spectrum {
    size: usize,
    power: Vec<f64>,
}

impl Spectrum {
    fn new(x: &[f32], size: usize, starts: impl Iterator<Item = usize>) -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(size);
        let window: Vec<f32> =
            (0..size).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / size as f32).cos()).collect();
        let mut power = vec![0.0f64; size / 2 + 1];
        let mut count = 0usize;
        let mut buf = vec![Complex32::new(0.0, 0.0); size];
        for start in starts {
            if start + size > x.len() {
                continue;
            }
            for (b, (s, w)) in buf.iter_mut().zip(x[start..start + size].iter().zip(&window)) {
                *b = Complex32::new(s * w, 0.0);
            }
            fft.process(&mut buf);
            for (p, c) in power.iter_mut().zip(&buf) {
                *p += c.norm_sqr() as f64;
            }
            count += 1;
        }
        if count > 0 {
            power.iter_mut().for_each(|p| *p /= count as f64);
        }
        Self { size, power }
    }

    /// All windows over the whole buffer.
    fn of(x: &[f32], size: usize) -> Self {
        let n = x.len().saturating_sub(size) / (size / 2) + 1;
        Self::new(x, size, (0..n).map(|i| i * size / 2))
    }

    fn bin(&self, hz: f32) -> usize {
        ((hz * self.size as f32 / FS).round() as usize).min(self.power.len() - 1)
    }

    /// Mean power per bin between two frequencies, in dB.
    fn density_db(&self, lo: f32, hi: f32) -> f32 {
        let (a, b) = (self.bin(lo), self.bin(hi).max(self.bin(lo) + 1));
        let mean = self.power[a..b].iter().sum::<f64>() / (b - a) as f64;
        (10.0 * mean.max(1e-30).log10()) as f32
    }

    /// Total power between two frequencies, in dB.
    fn band_db(&self, lo: f32, hi: f32) -> f32 {
        let (a, b) = (self.bin(lo), self.bin(hi).max(self.bin(lo) + 1));
        (10.0 * self.power[a..b].iter().sum::<f64>().max(1e-30).log10()) as f32
    }

    /// How far a narrow peak at `hz` stands above the bins around it, in dB.
    fn peak_prominence_db(&self, hz: f32) -> f32 {
        let c = self.bin(hz);
        let peak = self.power[c.saturating_sub(1)..=(c + 1).min(self.power.len() - 1)].iter().cloned().fold(0.0, f64::max);
        let mut around: Vec<f64> = (c.saturating_sub(12)..c.saturating_sub(3))
            .chain(c + 4..(c + 13).min(self.power.len()))
            .map(|i| self.power[i])
            .collect();
        around.sort_by(|a, b| a.total_cmp(b));
        let median = around.get(around.len() / 2).copied().unwrap_or(1e-30);
        (10.0 * (peak / median.max(1e-30)).log10()) as f32
    }
}

// ---------- frame statistics ----------

fn db(x: f64) -> f32 {
    (10.0 * x.max(1e-20).log10()) as f32
}

fn frame_rms_db(x: &[f32]) -> Vec<f32> {
    x.as_chunks::<FRAME>().0.iter().map(|f| db(f.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / FRAME as f64)).collect()
}

fn frame_peak_db(x: &[f32]) -> Vec<f32> {
    x.as_chunks::<FRAME>().0.iter().map(|f| 20.0 * f.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-10).log10()).collect()
}

fn percentile(v: &[f32], p: f32) -> f32 {
    if v.is_empty() {
        return -120.0;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    s[((s.len() - 1) as f32 * p).round() as usize]
}

/// One-pole low-pass, for band envelopes in the analysis (not the audio path).
fn lowpass(x: &[f32], hz: f32) -> Vec<f32> {
    let a = (-2.0 * std::f32::consts::PI * hz / FS).exp();
    let mut y = 0.0;
    x.iter()
        .map(|&s| {
            y = s + a * (y - s);
            y
        })
        .collect()
}

/// Reference speech curve: approximate long-term average speech spectrum, as 1/3-octave band
/// levels relative to the 1 kHz band (after Byrne et al. 1994, normal effort, rounded).
/// (centre Hz, dB). Only used for gentle, capped corrections.
const REFERENCE: [(f32, f32); 5] = [(160.0, 4.0), (315.0, 9.0), (800.0, 3.0), (3150.0, -5.0), (10_000.0, -11.0)];

fn third_octave_db(s: &Spectrum, centre: f32) -> f32 {
    let k = 2f32.powf(1.0 / 6.0);
    s.band_db(centre / k, centre * k)
}

// ---------- the scan ----------

/// Analyze a scan. `silence` and `speech` are raw 48 kHz mono, before any Cast processing.
/// `base` supplies everything the scan does not decide (intensity, AGC target, ...).
pub fn analyze(silence: &[f32], speech: &[f32], base: &ChainParams) -> ScanReport {
    // Noise floor and its character (ignore the first and last 0.5 s: clicks from starting).
    let trim = |x: &[f32]| -> Vec<f32> {
        let cut = (0.5 * FS) as usize;
        if x.len() > 3 * cut {
            x[cut..x.len() - cut].to_vec()
        } else {
            x.to_vec()
        }
    };
    let quiet = trim(silence);
    let quiet_frames = frame_rms_db(&quiet);
    // People cough, type or start talking during the "quiet" part. So the floor is the lower of
    // the quiet part's median and the quietest 10% of the whole recording. (A real Fantech clip
    // with talking in the first seconds put the floor at the speaking level before this.)
    let speech_rms = frame_rms_db(speech);
    // Frames of exact zeros are a noise gate or a muted moment, not the room: they don't count.
    let heard: Vec<f32> = quiet_frames.iter().chain(&speech_rms).copied().filter(|&l| l > DIGITAL_SILENCE_DBFS).collect();
    let quiet_level = percentile(&quiet_frames, 0.5);
    let noise_floor = if heard.is_empty() || quiet_level > DIGITAL_SILENCE_DBFS {
        quiet_level.min(percentile(&heard, 0.1))
    } else {
        percentile(&speech_rms, 0.1).max(GATED_FLOOR_DBFS)
    };
    let noise_spread = percentile(&quiet_frames, 0.95) - noise_floor;
    let noise_kind = if noise_spread > 10.0 {
        NoiseKind::Bursty
    } else if noise_floor > -65.0 {
        NoiseKind::Steady
    } else {
        NoiseKind::Quiet
    };

    let hum_hz = detect_hum(&quiet);
    let rumble = detect_rumble(&quiet);

    // Speech: frames clearly above the noise floor.
    let speech_peaks = frame_peak_db(speech);
    let loud = |i: &usize| speech_rms[*i] > noise_floor + SPEECH_ABOVE_FLOOR_DB;
    let mut talking: Vec<usize> = (0..speech_rms.len()).filter(loud).collect();
    // Loud is not always talking: the voice detector leaves out typing, clicks and doors. If it hardly
    // finds a voice (an unusual one) or this room's noise fools it, loudness decides alone.
    if !crate::listen::fooled(&quiet) {
        let sure = crate::listen::voice_moments(speech);
        let voice: Vec<usize> = talking.iter().copied().filter(|&i| sure[i] > 0.5).collect();
        if voice.len() >= MIN_SPEECH_FRAMES {
            talking = voice;
        }
    }
    let speech_found = talking.len() >= MIN_SPEECH_FRAMES;
    let talk_rms: Vec<f32> = talking.iter().map(|&i| speech_rms[i]).collect();
    let talk_peaks: Vec<f32> = talking.iter().map(|&i| speech_peaks[i]).collect();
    let speech_peak = percentile(&talk_peaks, 0.95);
    let speech_level = percentile(&talk_rms, 0.5);
    let snr = speech_level - noise_floor;
    let clipping = speech.iter().filter(|s| s.abs() >= 0.999).count() as f32 / speech.len().max(1) as f32 > 1e-4;
    let speech_lufs = integrated_lufs(speech);

    // Spectrum of the talking frames only.
    // Windows starting at talking frames, every 4th one (40 ms apart, so windows overlap).
    let speech_spec = Spectrum::new(speech, 4096, talking.iter().map(|&i| i * FRAME).step_by(4));
    let reference_density = speech_spec.density_db(1000.0, 4000.0);
    let bandwidth_hz = (1..96)
        .rev()
        .map(|k| k as f32 * 250.0)
        .find(|&f| speech_spec.density_db(f, f + 250.0) > reference_density - 50.0)
        .unwrap_or(250.0);
    let band_limited = speech_spec.density_db(8500.0, 12_000.0) < reference_density - 55.0;

    // Tone vs the reference curve. Only judged on a clean take: with typing or a loud room the
    // "talking" frames carry noise too (a real Fantech clip at 15 dB SNR with typing came out
    // -8 to -23 dB in every band). Deviations are centred on their median, so the result is the
    // voice's *shape*: a mic that is simply quieter overall, or an off anchor, is not "fixed".
    let tone = (snr_ok(snr) && noise_kind != NoiseKind::Bursty).then(|| {
        let one_k = third_octave_db(&speech_spec, 1000.0);
        let raw: Vec<f32> = REFERENCE.iter().map(|(hz, r)| third_octave_db(&speech_spec, *hz) - one_k - r).collect();
        // A band-limited mic has no air to fix; leave that band out of the shape.
        let used = if band_limited { &raw[..4] } else { &raw[..] };
        let centre = percentile(used, 0.5);
        ToneDeviation {
            boom: raw[0] - centre,
            mud: raw[1] - centre,
            boxy: raw[2] - centre,
            harsh: raw[3] - centre,
            air: if band_limited { 0.0 } else { raw[4] - centre },
        }
    });

    // Sibilance: typical peak of the 5.5-10 kHz band while talking.
    let hi = {
        let lo = lowpass(speech, 5500.0);
        let band: Vec<f32> = speech.iter().zip(&lo).map(|(s, l)| s - l).collect();
        lowpass(&band, 10_000.0)
    };
    let hi_peaks = frame_peak_db(&hi);
    let sibilance = percentile(&talking.iter().map(|&i| hi_peaks[i]).collect::<Vec<_>>(), 0.95);

    // Plosives: the low band (< 150 Hz) jumping well above its usual level while talking.
    let low_peaks = frame_peak_db(&lowpass(&lowpass(speech, 150.0), 150.0));
    let low_typical = percentile(&talking.iter().map(|&i| low_peaks[i]).collect::<Vec<_>>(), 0.5);
    let mut plosives = 0;
    let mut i = 0;
    while i < low_peaks.len() {
        if low_peaks[i] > low_typical + 12.0 && low_peaks[i] > noise_floor + 25.0 {
            plosives += 1;
            i += 15; // one per 150 ms burst
        } else {
            i += 1;
        }
    }
    // Per minute of reading: someone who starts late hasn't popped less.
    let reading = talking.last().map_or(0, |last| last + 1 - talking[0]);
    let plosives_per_min = plosives as f32 * 60.0 / ((reading * FRAME) as f32 / FS).max(1.0);

    // Room: how fast the level falls after a word ends (frames 20-150 ms after a drop).
    let mut slopes = Vec::new();
    for i in 1..speech_rms.len().saturating_sub(16) {
        let ending = speech_rms[i - 1] > speech_level - 6.0 && speech_rms[i] < speech_rms[i - 1] - 3.0;
        if !ending {
            continue;
        }
        let tail: Vec<f32> = speech_rms[i + 2..i + 15].to_vec();
        if tail.iter().any(|&l| l < noise_floor + 6.0) {
            // Fell straight into the floor: a dry room for this word. Count as fast decay.
            slopes.push(-60.0 / 0.15);
            continue;
        }
        // Least-squares slope in dB per second.
        let n = tail.len() as f32;
        let xm = (n - 1.0) / 2.0;
        let ym = tail.iter().sum::<f32>() / n;
        let num: f32 = tail.iter().enumerate().map(|(k, &y)| (k as f32 - xm) * (y - ym)).sum();
        let den: f32 = (0..tail.len()).map(|k| (k as f32 - xm).powi(2)).sum();
        let per_frame = num / den;
        // -0.2 dB per frame is a 3 s reverb, the longest reported. Flatter = still talking.
        if per_frame < -0.2 {
            slopes.push(per_frame * 100.0);
        }
    }
    let reverb_s = (slopes.len() >= 5 && snr_ok(snr)).then(|| {
        let s = percentile(&slopes, 0.5);
        (60.0 / -s).clamp(0.05, 3.0)
    });

    let mic_guess = if band_limited && bandwidth_hz <= 8_500.0 {
        "headset, Bluetooth or laptop mic (cuts off around 8 kHz)".to_string()
    } else if bandwidth_hz < 14_000.0 {
        "headset or budget USB mic".to_string()
    } else if noise_floor < -70.0 {
        "USB or XLR studio mic".to_string()
    } else {
        "USB mic".to_string()
    };

    let mut report = ScanReport {
        noise_floor_dbfs: noise_floor,
        noise_kind,
        hum_hz,
        rumble,
        bandwidth_hz,
        band_limited,
        speech_peak_dbfs: speech_peak,
        speech_lufs,
        snr_db: snr,
        clipping,
        tone,
        sibilance_dbfs: sibilance,
        plosives_per_min,
        reverb_s,
        mic_guess,
        speech_found,
        grades: None,
        actions: Vec::new(),
        tips: Vec::new(),
        params: *base,
        listened: None,
    };
    decide(&mut report, base);
    report
}

/// Turn the measurements into grades, a preset, and plain-words explanations.
fn decide(r: &mut ScanReport, base: &ChainParams) {
    if !r.speech_found {
        // Changing anything from too little speech would be guessing. Keep the base preset.
        r.params = *base;
        r.grades = None;
        r.actions = Vec::new();
        r.tips = vec![if r.noise_floor_dbfs < DIGITAL_SILENCE_DBFS {
            // A real room never measures this low: the mic is sending exact zeros.
            "Your mic is sending complete silence, so it is muted somewhere. Check the mute button on \
             the headset or its cable, that the mic isn't muted or at 0 in Windows Sound settings, and \
             that Settings > Privacy & security > Microphone lets desktop apps use it. Then scan again."
                .into()
        } else if r.noise_floor_dbfs > LOUD_ROOM_DBFS {
            format!(
                "The background is so loud ({:.0} dBFS) that Cast couldn't tell your voice from it. Get closer to \
                 the mic, turn off fans or music, or turn the mic's level down in Windows if everything sounds \
                 loud. Then read the text aloud and scan again.",
                r.noise_floor_dbfs
            )
        } else {
            "Cast couldn't hear enough speech to judge your voice. Check that the right mic is selected, \
             read the text aloud at your normal distance, then scan again."
                .into()
        }];
        return;
    }
    let mut p = *base;
    let mut did = Vec::new();
    let mut tips = Vec::new();

    // Stage 1: level.
    let gain = (TARGET_PEAK_DBFS - r.speech_peak_dbfs).clamp(-12.0, 24.0);
    let gain = (gain * 2.0).round() / 2.0;
    p.input_gain_db = gain;
    if gain.abs() >= 1.0 {
        did.push(format!(
            "{} your mic by {:.1} dB{} so speech peaks land around {:.0} dBFS",
            if gain > 0.0 { "Boosted" } else { "Turned down" },
            gain.abs(),
            if gain >= 24.0 { " (the most Cast adds)" } else { "" },
            r.speech_peak_dbfs + gain
        ));
    }
    if gain > 15.0 {
        tips.push("Your mic is very quiet. Turn its level up in Windows (Sound settings > your mic > Properties > Levels) or move closer: boosting in software also boosts noise.".into());
    }
    if r.clipping {
        tips.push("Your voice is clipping (hitting the top of the mic's range). Turn the mic's input level down in Windows or move back a little.".into());
    }

    // Stage 2: rumble and hum.
    p.highpass.enabled = r.rumble;
    if r.rumble {
        did.push(format!("Turned on the rumble filter at {:.0} Hz (low-frequency noise found)", p.highpass.hz));
        tips.push("There's low rumble in your room (a desk thumping, traffic, an AC unit). A shock mount or moving the mic off the desk helps.".into());
    }
    match r.hum_hz {
        Some(hz) => {
            p.hum = Hum { enabled: true, mains_hz: hz, harmonics: 4 };
            did.push(format!("Removed {hz:.0} Hz electrical hum and its harmonics"));
            tips.push("Hum detected: check the mic cable, try another USB port, or unplug chargers near the mic.".into());
        }
        None => p.hum.enabled = false,
    }

    // Stage 3: how hard the AI works.
    p.denoise.max_reduction_db = denoise_for_snr(r.snr_db);
    did.push(format!(
        "Set noise removal to {} (your voice is {:.0} dB above the background{})",
        match p.denoise.max_reduction_db as u32 {
            15 => "light",
            30 => "medium",
            _ => "strong",
        },
        r.snr_db,
        match r.noise_kind {
            NoiseKind::Bursty => ", with bursts like typing",
            NoiseKind::Steady => ", with steady noise like a fan",
            NoiseKind::Quiet => "",
        }
    ));
    if r.snr_db < 20.0 {
        tips.push("There's a lot of background noise for how loud your voice is. Getting closer to the mic helps more than anything else.".into());
    }

    // Stage 7: expander just above where the (boosted, denoised) background will sit.
    p.expander.threshold_db = expander_threshold(r.noise_floor_dbfs, gain);
    // Remember the room, for auto-adapt and quick re-tune.
    p.room = Room { floor_dbfs: Some(r.noise_floor_dbfs), speech_dbfs: Some(r.noise_floor_dbfs + r.snr_db) };

    // Stage 9: gentle tone correction (half the deviation, only past 3 dB, capped at 4 dB).
    match &r.tone {
        None => {
            p.eq.boom_db = 0.0;
            p.eq.mud_db = 0.0;
            p.eq.box_db = 0.0;
            p.eq.harsh_db = 0.0;
            p.eq.air_db = 0.0;
            did.push("Left the tone alone: too much background noise in the scan to judge it fairly".into());
        }
        Some(t) => {
            let fix = |dev: f32| if dev.abs() > 3.0 { (-dev * 0.5).clamp(-4.0, 4.0) } else { 0.0 };
            p.eq.boom_db = fix(t.boom);
            p.eq.mud_db = fix(t.mud);
            p.eq.box_db = fix(t.boxy);
            p.eq.harsh_db = fix(t.harsh);
            p.eq.air_db = if r.band_limited { 0.0 } else { fix(t.air) };
            // The base preset may have the EQ off ("natural"): these fixes need it on.
            p.eq.enabled |= [p.eq.boom_db, p.eq.mud_db, p.eq.box_db, p.eq.harsh_db, p.eq.air_db].iter().any(|&db| db != 0.0);
            // (band, what too much sounds like, what too little sounds like, value)
            let bands = [
                ("the low body around 150 Hz", "boomy", "thin", p.eq.boom_db),
                ("the lower mids around 300 Hz", "muddy", "hollow", p.eq.mud_db),
                ("the mids around 800 Hz", "boxy", "scooped", p.eq.box_db),
                ("the presence around 3.5 kHz", "harsh", "distant", p.eq.harsh_db),
                ("the air above 10 kHz", "hissy", "dull", p.eq.air_db),
            ];
            for (band, too_much, too_little, v) in bands {
                if v < 0.0 {
                    did.push(format!("Lowered {band} ({v:.1} dB): your voice was {too_much} there"));
                } else if v > 0.0 {
                    did.push(format!("Lifted {band} (+{v:.1} dB): your voice was {too_little} there"));
                }
            }
            if t.boom > 6.0 {
                tips.push("Your voice is boomy: you may be very close to the mic. Backing off a few centimetres evens it out.".into());
            }
        }
    }

    // Stage 10: de-esser starts a little under your typical sibilance (after the gain).
    p.deesser.threshold_db = (r.sibilance_dbfs + gain - 4.0).clamp(-45.0, -12.0);

    // Stage 8: plosives.
    if r.plosives_per_min > 6.0 {
        p.plosive.enabled = true;
        did.push(format!("Made sure the pop filter is on ({:.0} pops per minute)", r.plosives_per_min));
        tips.push("Lots of \"p\" and \"b\" pops: a foam windscreen or angling the mic slightly to the side fixes this at the source.".into());
    }

    // Stage 11: compressor starts just above your typical speaking level (after the gain).
    let typical_rms = r.speech_peak_dbfs - 12.0 + gain;
    p.compressor.threshold_db = (typical_rms + 2.0).clamp(-30.0, -12.0);

    // Room.
    if let Some(rt) = r.reverb_s {
        if rt > 0.5 {
            tips.push(format!("Your room is echoey (about {rt:.1} s of reverb). Soft things around you (curtains, a rug, a bookshelf) help; Cast's de-reverb comes later."));
        }
    }
    if r.band_limited {
        tips.push("Your mic cuts off the top of your voice (common with headsets and Bluetooth). Cast's treble restore comes in a later version.".into());
    }

    // Grades.
    let noise = match r.snr_db {
        s if s >= 40.0 => Grade::A,
        s if s >= 30.0 => Grade::B,
        s if s >= 20.0 => Grade::C,
        s if s >= 12.0 => Grade::D,
        _ => Grade::F,
    };
    let room = r.reverb_s.map(|t| match t {
        t if t < 0.3 => Grade::A,
        t if t < 0.5 => Grade::B,
        t if t < 0.8 => Grade::C,
        _ => Grade::D,
    });
    let tone = r.tone.map(|t| {
        let worst = [t.boom, t.mud, t.boxy, t.harsh, t.air].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        match worst {
            w if w < 3.0 => Grade::A,
            w if w < 6.0 => Grade::B,
            w if w < 9.0 => Grade::C,
            _ => Grade::D,
        }
    });
    let level = if r.clipping {
        Grade::D
    } else {
        match r.speech_peak_dbfs {
            pk if (-18.0..=-6.0).contains(&pk) => Grade::A,
            pk if (-24.0..=-3.0).contains(&pk) => Grade::B,
            pk if pk > -36.0 => Grade::C,
            _ => Grade::D,
        }
    };
    let mic = match r.bandwidth_hz {
        b if b >= 15_000.0 => Grade::A,
        b if b >= 11_000.0 => Grade::B,
        b if b >= 7_500.0 => Grade::C,
        _ => Grade::D,
    };
    // Average over the areas that were actually graded.
    let graded: Vec<Grade> = [Some(noise), room, tone, Some(level), Some(mic)].into_iter().flatten().collect();
    let overall = Grade::from_points(graded.iter().map(|g| g.points()).sum::<f32>() / graded.len() as f32);

    r.grades = Some(Grades { noise, room, tone, level, mic, overall });
    r.params = p;
    r.actions = did;
    r.tips = tips;
}

/// Tip shown when Windows processes the mic before Cast does.
pub const ENHANCEMENTS_TIP: &str = "Windows audio enhancements are on for this mic, so Windows processes your \
voice before Cast does and the two fight each other. Turn them off: Settings > System > Sound > your mic > \
Audio enhancements: Off.";

// ---------- shared room decisions (analyze and quick_retune) ----------

/// Hum: a sharp line at 50 or 60 Hz or its 2nd/3rd harmonic, in the silence.
fn detect_hum(quiet: &[f32]) -> Option<f32> {
    let fine = Spectrum::of(quiet, 16_384);
    let hum_score = |base_hz: f32| (1..=3).map(|h| fine.peak_prominence_db(base_hz * h as f32)).fold(f32::MIN, f32::max);
    let (h50, h60) = (hum_score(50.0), hum_score(60.0));
    let hz = match (h50 >= 15.0, h60 >= 15.0) {
        (false, false) => return None,
        _ if h60 > h50 => 60.0,
        _ => 50.0,
    };
    (hum_level_db(quiet, hz) > HUM_AUDIBLE_DBFS).then_some(hz)
}

/// Quieter hum than this can't be heard, however far it stands out of an even quieter background (the
/// same bar as for rumble).
const HUM_AUDIBLE_DBFS: f32 = -75.0;

/// Level of `hz` and its 2nd and 3rd harmonic together, dBFS RMS.
fn hum_level_db(quiet: &[f32], hz: f32) -> f32 {
    // One second at a time (whole cycles), so mains drifting a little doesn't matter.
    let seconds = quiet.as_chunks::<{ SAMPLE_RATE as usize }>().0.iter();
    let count = seconds.len().max(1) as f64;
    let power: f64 = seconds
        .flat_map(|x| (1..=3).map(move |h| tone_power(x, hz * h as f32)))
        .sum();
    db(power / count)
}

/// Mean-square level of one frequency in `x`.
fn tone_power(x: &[f32], hz: f32) -> f64 {
    let step = std::f64::consts::TAU * hz as f64 / FS as f64;
    let (re, im) = x.iter().enumerate().fold((0.0, 0.0), |(re, im), (i, &s)| {
        let (sin, cos) = (step * i as f64).sin_cos();
        (re + s as f64 * cos, im + s as f64 * sin)
    });
    2.0 * (re * re + im * im) / (x.len() as f64).powi(2)
}

/// Rumble: low-frequency noise well above the low-mid noise, and not negligible.
fn detect_rumble(quiet: &[f32]) -> bool {
    let quiet_spec = Spectrum::of(quiet, 4096);
    let lows = lowpass(&lowpass(quiet, 80.0), 80.0);
    let rumble_level = db(lows.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / lows.len().max(1) as f64);
    quiet_spec.density_db(20.0, 80.0) > quiet_spec.density_db(150.0, 400.0) + 10.0 && rumble_level > -75.0
}

/// Stage 3: how hard the AI works, from how far the voice is above the background.
fn denoise_for_snr(snr_db: f32) -> f32 {
    if snr_db > 40.0 {
        15.0
    } else if snr_db > 25.0 {
        30.0
    } else {
        45.0
    }
}

/// Stage 7: expander just above where the (boosted, denoised) background will sit.
fn expander_threshold(floor_dbfs: f32, gain_db: f32) -> f32 {
    (floor_dbfs + gain_db + 6.0).clamp(-60.0, -35.0)
}

// ---------- quick re-tune (auto-adapt, SPEC section 6) ----------

/// Seconds of silence `quick_retune` is meant for.
pub const RETUNE_SECS: f32 = 5.0;

/// Typical gap between the speech peak the input gain aims at and the median talking RMS, to guess the
/// speech level when a preset carries no `room.speech_dbfs` (it wasn't made by a scan).
const SPEECH_CREST_DB: f32 = 15.0;

/// "Quick re-tune" after the room changed: from ~5 s of silence (raw mic, 48 kHz mono) redo only the
/// decisions that depend on the background: noise removal strength, expander threshold, hum notches
/// and the rumble filter. Everything about the voice (gain, tone, de-esser, compressor ...) stays as in
/// `current`. The new floor is stored in `room.floor_dbfs`, so the engine's "environment changed" flag
/// compares with it from then on. Returns `current` unchanged for less than 1 s of audio or a mic that
/// sends digital silence (muted).
pub fn quick_retune(silence: &[f32], current: &ChainParams) -> ChainParams {
    let mut p = *current;
    let cut = (0.25 * FS) as usize;
    let quiet = if silence.len() > 4 * cut { &silence[cut..silence.len() - cut] } else { silence };
    let frames = frame_rms_db(quiet);
    if frames.len() < 100 {
        return p;
    }
    let floor = percentile(&frames, 0.5);
    if floor < DIGITAL_SILENCE_DBFS {
        return p;
    }
    let speech = current.room.speech_dbfs.unwrap_or(TARGET_PEAK_DBFS - current.input_gain_db - SPEECH_CREST_DB);
    p.denoise.max_reduction_db = denoise_for_snr(speech - floor);
    p.expander.threshold_db = expander_threshold(floor, current.input_gain_db);
    p.highpass.enabled = detect_rumble(quiet);
    match detect_hum(quiet) {
        Some(hz) => p.hum = Hum { enabled: true, mains_hz: hz, harmonics: 4 },
        None => p.hum.enabled = false,
    }
    p.room = Room { floor_dbfs: Some(floor), speech_dbfs: current.room.speech_dbfs };
    p
}

/// Checks that need the live system, not the audio: Windows audio enhancements on the scanned mic
/// (SPEC section 4). Adds a tip at the top when they are on. Does nothing off Windows.
pub fn add_system_checks(report: &mut ScanReport, input: Option<&str>) {
    if enhancements_on(input) {
        report.tips.insert(0, ENHANCEMENTS_TIP.into());
    }
}

#[cfg(windows)]
fn enhancements_on(input: Option<&str>) -> bool {
    crate::winaudio::enhancements(input) == crate::winaudio::Enhancements::On
}

#[cfg(not(windows))]
fn enhancements_on(_input: Option<&str>) -> bool {
    false
}

/// Save tuned settings as the per-mic profile of the scanned mic (keyed by its stable Windows
/// endpoint id, so `cast run --auto` and the app pick it up whenever that mic is in use).
/// Returns the mic's name.
#[cfg(windows)]
pub fn save_mic_profile(params: &ChainParams, input: Option<&str>) -> crate::Result<String> {
    let (id, name) = crate::winaudio::find_capture(input).ok_or("couldn't find that mic to save its profile")?;
    let path = crate::profiles::default_path();
    let mut store = crate::profiles::ProfileStore::load(&path)?;
    store.set_mic(&id, &name, *params);
    store.save(&path)?;
    Ok(name)
}

#[cfg(not(windows))]
pub fn save_mic_profile(_params: &ChainParams, _input: Option<&str>) -> crate::Result<String> {
    Err("per-mic profiles need Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn noise(seed: &mut u32, amp: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|_| {
                *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (*seed as f32 / u32::MAX as f32 - 0.5) * 2.0 * amp
            })
            .collect()
    }

    /// Speech-like test signal: harmonics of 140 Hz with a falling spectrum, plus a little
    /// high-frequency hiss for sibilance, switched on and off like words.
    fn voice(amp: f32, secs: f32, seed: &mut u32) -> Vec<f32> {
        let n = (secs * FS) as usize;
        let hiss = noise(seed, 1.0, n);
        (0..n)
            .map(|i| {
                let t = i as f32 / FS;
                let on = if (t * 3.0) as u32 % 4 == 3 { 0.0 } else { 1.0 };
                let tone: f32 = (1..40).map(|h| (2.0 * PI * 140.0 * h as f32 * t).sin() / h as f32).sum();
                on * amp * (0.5 * tone + 0.05 * hiss[i])
            })
            .collect()
    }

    fn base() -> ChainParams {
        ChainParams::default()
    }

    #[test]
    fn quiet_mic_gets_boosted_to_the_target() {
        let mut seed = 1;
        let silence = noise(&mut seed, 0.0003, (8.0 * FS) as usize);
        let mut speech = voice(0.05, 18.0, &mut seed);
        speech.iter_mut().zip(noise(&mut seed, 0.0003, (18.0 * FS) as usize)).for_each(|(s, n)| *s += n);
        let r = analyze(&silence, &speech, &base());
        let after = r.speech_peak_dbfs + r.params.input_gain_db;
        assert!((after - TARGET_PEAK_DBFS).abs() < 1.0, "peak {} + gain {} = {after}", r.speech_peak_dbfs, r.params.input_gain_db);
        assert!(r.params.input_gain_db > 6.0);
        assert!(r.snr_db > 25.0, "{}", r.snr_db);
        assert!(!r.rumble && r.hum_hz.is_none() && !r.clipping);
        assert!(r.actions.iter().any(|a| a.starts_with("Boosted")));
    }

    #[test]
    fn hum_is_found_at_the_right_mains_frequency() {
        for mains in [50.0f32, 60.0] {
            let mut seed = 2;
            let mut silence = noise(&mut seed, 0.0005, (8.0 * FS) as usize);
            for (i, s) in silence.iter_mut().enumerate() {
                let t = i as f32 / FS;
                *s += 0.003 * (2.0 * PI * mains * t).sin() + 0.002 * (2.0 * PI * 2.0 * mains * t).sin();
            }
            let speech = voice(0.2, 18.0, &mut seed);
            let r = analyze(&silence, &speech, &base());
            assert_eq!(r.hum_hz, Some(mains));
            assert!(r.params.hum.enabled && r.params.hum.mains_hz == mains);
        }
    }

    #[test]
    fn rumble_turns_the_high_pass_on() {
        let mut seed = 3;
        let hiss = noise(&mut seed, 0.0005, (8.0 * FS) as usize);
        let rumble = lowpass(&lowpass(&noise(&mut seed, 0.2, (8.0 * FS) as usize), 40.0), 40.0);
        let silence: Vec<f32> = hiss.iter().zip(&rumble).map(|(a, b)| a + b).collect();
        let r = analyze(&silence, &voice(0.2, 18.0, &mut seed), &base());
        assert!(r.rumble);
        assert!(r.params.highpass.enabled);
        let r = analyze(&hiss, &voice(0.2, 18.0, &mut seed), &base());
        assert!(!r.rumble && !r.params.highpass.enabled, "no rumble, high-pass stays off");
    }

    #[test]
    fn band_limited_mic_is_recognized() {
        let mut seed = 4;
        let silence = noise(&mut seed, 0.0003, (8.0 * FS) as usize);
        let full = voice(0.2, 18.0, &mut seed);
        // What a 16 kHz headset/Bluetooth link does: nothing survives above ~8 kHz.
        use crate::metrics::{downsample_48k_to_16k, upsample_16k_to_48k};
        let narrow = upsample_16k_to_48k(&downsample_48k_to_16k(&full));
        let r_full = analyze(&silence, &full, &base());
        let r_narrow = analyze(&silence, &narrow, &base());
        assert!(!r_full.band_limited, "full band: {} Hz", r_full.bandwidth_hz);
        assert!(r_narrow.bandwidth_hz < r_full.bandwidth_hz);
        assert!(r_narrow.band_limited, "narrow: {} Hz", r_narrow.bandwidth_hz);
        assert_eq!(r_narrow.params.eq.air_db, 0.0, "no air boost on a mic that has none");
    }

    #[test]
    fn noisy_room_gets_stronger_noise_removal_and_a_tip() {
        let mut seed = 5;
        let silence = noise(&mut seed, 0.03, (8.0 * FS) as usize);
        let mut speech = voice(0.3, 18.0, &mut seed);
        speech.iter_mut().zip(noise(&mut seed, 0.03, (18.0 * FS) as usize)).for_each(|(s, n)| *s += n);
        let r = analyze(&silence, &speech, &base());
        assert!(r.snr_db < 25.0, "{}", r.snr_db);
        assert_eq!(r.params.denoise.max_reduction_db, 45.0);
        assert!(matches!(r.grades.unwrap().noise, Grade::C | Grade::D | Grade::F));
    }

    #[test]
    fn typing_is_bursty_noise() {
        let mut seed = 6;
        let mut silence = noise(&mut seed, 0.0003, (8.0 * FS) as usize);
        for k in 0..40 {
            let at = (0.6 * FS) as usize + k * 7000;
            for s in &mut silence[at..at + 200] {
                *s += 0.05;
            }
        }
        // Real background under the speech too, so the floor is the room, not digital silence.
        let mut speech = voice(0.2, 18.0, &mut seed);
        speech.iter_mut().zip(noise(&mut seed, 0.0003, (18.0 * FS) as usize)).for_each(|(s, n)| *s += n);
        let r = analyze(&silence, &speech, &base());
        assert_eq!(r.noise_kind, NoiseKind::Bursty);
        // The same room without the typing is not bursty.
        let calm = noise(&mut seed, 0.0003, (8.0 * FS) as usize);
        assert_ne!(analyze(&calm, &speech, &base()).noise_kind, NoiseKind::Bursty);
    }

    #[test]
    fn talking_during_the_quiet_part_does_not_fool_the_floor() {
        // Like the real Fantech clip: true floor ~-60 dB, but the "quiet" window has talking in it.
        let mut seed = 8;
        let floor = 0.0017; // uniform +-0.0017 -> about -60 dBFS RMS
        let mut silence = noise(&mut seed, floor, (8.0 * FS) as usize);
        let early_words = voice(0.05, 6.0, &mut seed);
        silence[(1.0 * FS) as usize..(7.0 * FS) as usize]
            .iter_mut()
            .zip(&early_words)
            .for_each(|(s, v)| *s += v);
        let mut speech = voice(0.05, 18.0, &mut seed);
        speech.iter_mut().zip(noise(&mut seed, floor, (18.0 * FS) as usize)).for_each(|(s, n)| *s += n);
        let r = analyze(&silence, &speech, &base());
        assert!(r.noise_floor_dbfs < -55.0, "floor {} should be the room, not the talking", r.noise_floor_dbfs);
        assert!(r.speech_found);
        assert!(r.snr_db > 15.0, "{}", r.snr_db);
        assert!(r.params.input_gain_db > 6.0);
    }

    #[test]
    fn no_speech_gives_an_honest_answer_and_changes_nothing() {
        let mut seed = 10;
        let silence = noise(&mut seed, 0.001, (8.0 * FS) as usize);
        let speech = noise(&mut seed, 0.001, (18.0 * FS) as usize);
        let r = analyze(&silence, &speech, &base());
        assert!(!r.speech_found);
        assert!(r.grades.is_none());
        assert_eq!(r.params, base());
        assert!(r.actions.is_empty());
        assert!(r.tips[0].contains("couldn't hear enough speech"));
    }

    fn add(x: &mut [f32], y: &[f32]) {
        x.iter_mut().zip(y).for_each(|(a, b)| *a += b);
    }

    /// Short 55 Hz thumps ("p" pops), one per second.
    fn pops(amp: f32, secs: f32) -> Vec<f32> {
        (0..(secs * FS) as usize)
            .map(|i| {
                let t = i as f32 / FS;
                if t % 1.0 < 0.05 { amp * (2.0 * PI * 55.0 * (t % 1.0)).sin() } else { 0.0 }
            })
            .collect()
    }

    #[test]
    fn what_the_scan_says_it_did_is_switched_on() {
        let mut seed = 40;
        let silence = noise(&mut seed, 0.0003, (8.0 * FS) as usize);
        let mut speech = voice(0.1, 18.0, &mut seed);
        add(&mut speech, &noise(&mut seed, 0.0003, (18.0 * FS) as usize));
        add(&mut speech, &pops(0.5, 18.0));
        for name in ["natural", "off"] {
            let r = analyze(&silence, &speech, &ChainParams::preset(name).unwrap());
            assert!(r.actions.iter().any(|a| a.contains("your voice was")), "{:?}", r.actions);
            assert!(r.params.eq.enabled, "{name}: tone fixes were reported but the EQ is off");
            assert!(r.actions.iter().any(|a| a.contains("pop filter is on")), "{:?}", r.actions);
            assert!(r.params.plosive.enabled, "{name}: the pop filter was reported on, but it is off");
        }
    }

    #[test]
    fn a_mic_too_quiet_to_fix_is_not_said_to_reach_the_target() {
        let mut seed = 41;
        let silence = noise(&mut seed, 0.000_01, (8.0 * FS) as usize);
        let mut speech = voice(0.002, 18.0, &mut seed);
        add(&mut speech, &noise(&mut seed, 0.000_01, (18.0 * FS) as usize));
        let r = analyze(&silence, &speech, &base());
        assert_eq!(r.params.input_gain_db, 24.0);
        let lands = r.speech_peak_dbfs + 24.0;
        assert!(lands < -20.0);
        let said = r.actions.iter().find(|a| a.starts_with("Boosted")).unwrap();
        assert!(!said.contains("around -12 dBFS"), "peaks land at {lands:.0}: {said}");
    }

    #[test]
    fn a_mic_with_a_noise_gate_gets_a_believable_background() {
        // Many headsets send exact zeros between words.
        let mut seed = 42;
        let silence = vec![0.0; (8.0 * FS) as usize];
        let speech = voice(0.1, 18.0, &mut seed);
        let r = analyze(&silence, &speech, &base());
        assert!(r.speech_found);
        assert!(r.noise_floor_dbfs >= -100.0, "background {} dBFS", r.noise_floor_dbfs);
        assert!(r.snr_db < 100.0, "voice {} dB above the background", r.snr_db);
    }

    #[test]
    fn starting_to_read_late_does_not_change_the_pop_count() {
        let mut seed = 43;
        let silence = noise(&mut seed, 0.0003, (8.0 * FS) as usize);
        let mut reading = voice(0.1, 9.0, &mut seed);
        add(&mut reading, &pops(0.5, 9.0));
        let mut late = noise(&mut seed, 0.0003, (18.0 * FS) as usize);
        add(&mut late[(9.0 * FS) as usize..], &reading);
        let on_time = analyze(&silence, &reading, &base()).plosives_per_min;
        let late = analyze(&silence, &late, &base()).plosives_per_min;
        assert!(on_time > 40.0, "{on_time}");
        assert!((late / on_time - 1.0).abs() < 0.15, "{late} pops per minute started late, {on_time} on time");
    }

    #[test]
    fn a_room_too_loud_to_hear_you_is_called_loud() {
        let mut seed = 44;
        let silence = noise(&mut seed, 0.05, (8.0 * FS) as usize);
        let mut speech = voice(0.03, 18.0, &mut seed);
        add(&mut speech, &noise(&mut seed, 0.05, (18.0 * FS) as usize));
        let r = analyze(&silence, &speech, &base());
        assert!(!r.speech_found);
        assert!(r.tips[0].contains("background"), "{}", r.tips[0]);
    }

    #[test]
    fn a_very_echoey_room_is_noticed() {
        // Bursts of noise dying away over 1.5 s (RT60), like a voice in an empty tiled room.
        let mut seed = 45;
        let quiet = 0.0003;
        let silence = noise(&mut seed, quiet, (8.0 * FS) as usize);
        let mut speech = noise(&mut seed, quiet, (18.0 * FS) as usize);
        let source = noise(&mut seed, 0.2, (18.0 * FS) as usize);
        let fall = 10f32.powf(-3.0 / (1.5 * FS));
        let mut tail = 0.0;
        for (i, s) in speech.iter_mut().enumerate() {
            let talking = (i as f32 / FS) % 0.9 < 0.5;
            tail = if talking { 0.6 } else { tail * fall };
            *s += source[i] * if talking { 1.0 } else { tail };
        }
        let r = analyze(&silence, &speech, &base());
        let rt = r.reverb_s.expect("an echoey room must get a result");
        assert!((1.2..1.9).contains(&rt), "{rt}");
        assert!(r.tips.iter().any(|t| t.contains("echoey")));
    }

    #[test]
    fn a_muted_mic_is_called_out_as_muted() {
        let r = analyze(&vec![0.0; (8.0 * FS) as usize], &vec![0.0; (18.0 * FS) as usize], &base());
        assert!(!r.speech_found);
        assert!(r.tips[0].contains("muted"), "{}", r.tips[0]);
        // Quiet but real noise is not "muted".
        let mut seed = 11;
        let r = analyze(&noise(&mut seed, 0.0001, (8.0 * FS) as usize), &noise(&mut seed, 0.0001, (18.0 * FS) as usize), &base());
        assert!(!r.tips[0].contains("muted"));
    }

    #[test]
    fn report_round_trips_as_json() {
        let mut seed = 7;
        let r = analyze(&noise(&mut seed, 0.0003, (8.0 * FS) as usize), &voice(0.2, 18.0, &mut seed), &base());
        let json = serde_json::to_string(&r).unwrap();
        let back: ScanReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back.grades, r.grades);
        assert!(!r.actions.is_empty());
    }

    fn retune_base() -> ChainParams {
        let mut p = ChainParams {
            input_gain_db: 6.0,
            room: Room { floor_dbfs: Some(-70.0), speech_dbfs: Some(-30.0) },
            ..ChainParams::default()
        };
        p.eq.mud_db = -3.0; // a voice setting: must survive a re-tune
        p
    }

    #[test]
    fn scan_remembers_the_room() {
        let mut seed = 30;
        let silence = noise(&mut seed, 0.0003, (8.0 * FS) as usize);
        let speech = voice(0.2, 18.0, &mut seed);
        let r = analyze(&silence, &speech, &base());
        assert_eq!(r.params.room.floor_dbfs, Some(r.noise_floor_dbfs));
        assert_eq!(r.params.room.speech_dbfs, Some(r.noise_floor_dbfs + r.snr_db));
    }

    #[test]
    fn quick_retune_follows_a_louder_room_and_keeps_the_voice_settings() {
        let mut seed = 31;
        let silence = noise(&mut seed, 0.03, (5.0 * FS) as usize); // uniform: RMS 0.03/sqrt(3) = -35.2 dBFS
        let p = quick_retune(&silence, &retune_base());
        let floor = p.room.floor_dbfs.unwrap();
        assert!((floor + 35.2).abs() < 1.0, "{floor}");
        assert_eq!(p.denoise.max_reduction_db, 45.0, "voice only ~5 dB above the room: strong");
        assert_eq!(p.expander.threshold_db, -35.0);
        assert_eq!(p.room.speech_dbfs, Some(-30.0));
        assert_eq!(p.eq.mud_db, -3.0);
        assert_eq!(p.input_gain_db, 6.0);
        assert!(!p.hum.enabled && !p.highpass.enabled);
    }

    #[test]
    fn quick_retune_in_a_quiet_room_goes_light() {
        let mut seed = 32;
        let silence = noise(&mut seed, 0.0003, (5.0 * FS) as usize); // -75 dBFS
        let p = quick_retune(&silence, &retune_base());
        assert_eq!(p.denoise.max_reduction_db, 15.0);
        assert_eq!(p.expander.threshold_db, -60.0);
    }

    #[test]
    fn quick_retune_finds_new_hum_and_rumble() {
        let mut seed = 33;
        let mut silence = noise(&mut seed, 0.0005, (5.0 * FS) as usize);
        for (i, s) in silence.iter_mut().enumerate() {
            let t = i as f32 / FS;
            *s += 0.003 * (2.0 * PI * 60.0 * t).sin() + 0.002 * (2.0 * PI * 120.0 * t).sin();
        }
        let p = quick_retune(&silence, &retune_base());
        assert!(p.hum.enabled && p.hum.mains_hz == 60.0);

        let rumble = lowpass(&lowpass(&noise(&mut seed, 0.2, (5.0 * FS) as usize), 40.0), 40.0);
        let hiss = noise(&mut seed, 0.0005, (5.0 * FS) as usize);
        let silence: Vec<f32> = hiss.iter().zip(&rumble).map(|(a, b)| a + b).collect();
        let mut base = retune_base();
        base.hum = Hum { enabled: true, mains_hz: 50.0, harmonics: 4 };
        let p = quick_retune(&silence, &base);
        assert!(p.highpass.enabled, "rumble found");
        assert!(!p.hum.enabled, "the old hum is gone");
    }

    #[test]
    fn quick_retune_leaves_a_muted_or_short_clip_alone() {
        let base = retune_base();
        let zeros = vec![0.0; (5.0 * FS) as usize];
        assert_eq!(quick_retune(&zeros, &base), base);
        let mut seed = 34;
        assert_eq!(quick_retune(&noise(&mut seed, 0.03, (0.5 * FS) as usize), &base), base);
    }

    #[test]
    fn quick_retune_guesses_the_voice_level_without_a_scan() {
        let mut seed = 35;
        let p = ChainParams::default(); // no scan, gain 0: speech guessed at -12 - 15 = -27 dBFS
        let silence = noise(&mut seed, 0.0003, (5.0 * FS) as usize); // -75: 48 dB below
        let r = quick_retune(&silence, &p);
        assert_eq!(r.denoise.max_reduction_db, 15.0);
        assert!(r.room.floor_dbfs.is_some() && r.room.speech_dbfs.is_none());
    }

    #[test]
    fn hum_nobody_can_hear_is_left_alone() {
        // A very quiet mic: hum at -89 dBFS stands 20 dB out of a -106 dBFS background, on paper.
        let mut seed = 36;
        let mut silence = noise(&mut seed, 0.000_01, (8.0 * FS) as usize);
        for (i, s) in silence.iter_mut().enumerate() {
            *s += 0.000_05 * (2.0 * PI * 50.0 * i as f32 / FS).sin();
        }
        let r = analyze(&silence, &voice(0.2, 18.0, &mut seed), &base());
        assert_eq!(r.hum_hz, None);
        assert!(!r.params.hum.enabled);
        assert!(!r.tips.iter().any(|t| t.contains("Hum")), "{:?}", r.tips);
        assert!(!quick_retune(&silence, &retune_base()).hum.enabled);
    }
}
