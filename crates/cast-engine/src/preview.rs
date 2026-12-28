//! Mic Scan "A/B" preview (SPEC §4): play the scan clip raw, flip to processed at the same spot.
//!
//! - [`Player`] plays a 48 kHz mono buffer to an output device and [`Player::switch`]es buffers
//!   without moving the playhead (5 ms crossfade, so the flip doesn't click).
//! - [`ab_buffers`] renders a scan clip through the chain and returns the two buffers aligned
//!   sample-for-sample and loudness-matched, so the comparison is about sound, not level or delay.
//!
//! Everything here is control-side. The audio callback ([`Playhead::render`]) never allocates, locks,
//! logs or frees: new buffers reach it through an `rtrb` ring (wait-free), and the [`Player`] keeps a
//! clone of every buffer it handed over, so the callback dropping its `Arc` is only a refcount
//! decrement, never the last one (which would free the `Vec` on the audio thread).

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::convert::Playback;
use crate::devices::{find_listening_device, pick_config};
use crate::metrics::{estimate_delay, integrated_lufs};
use crate::offline::Renderer;
use crate::{ChainParams, EngineKind, Result, SAMPLE_RATE};

/// Crossfade length when switching buffers: 5 ms.
const FADE: usize = 240;
/// Pending switches the callback hasn't picked up yet. Clicking faster than one per callback (~10 ms)
/// is the only way to fill it; extra switches are then dropped, which is harmless.
const SWITCH_QUEUE: usize = 8;

type Buffer = Arc<Vec<f32>>;

/// State shared between the control side and the callback. Atomics only.
#[derive(Default)]
struct Shared {
    /// Playhead in samples.
    position: AtomicUsize,
    /// Length of the buffer now playing.
    len: AtomicUsize,
    finished: AtomicBool,
    looping: AtomicBool,
}

/// The callback side: owns the current buffer and the playhead. Device-free, so it's unit-tested.
struct Playhead {
    current: Buffer,
    /// The buffer being faded out, and how far into the fade we are.
    previous: Option<Buffer>,
    fade: usize,
    pos: usize,
    incoming: Consumer<Buffer>,
    shared: Arc<Shared>,
}

impl Playhead {
    fn new(audio: Buffer, incoming: Consumer<Buffer>, shared: Arc<Shared>) -> Self {
        shared.len.store(audio.len(), Relaxed);
        Self { current: audio, previous: None, fade: 0, pos: 0, incoming, shared }
    }

    /// Fills interleaved `data` (mono copied to every channel). Real-time safe.
    fn render<T: Sample + FromSample<f32>>(&mut self, data: &mut [T], channels: usize) {
        // Take the newest switch request; older ones queued behind it are skipped.
        while let Ok(next) = self.incoming.pop() {
            if self.previous.is_none() || self.fade >= FADE / 2 {
                // Fade out what's audible now. (Mid-fade, keep the older one fading: no pile-up.)
                self.previous = Some(std::mem::replace(&mut self.current, next));
                self.fade = 0;
            } else {
                self.current = next;
            }
            self.shared.len.store(self.current.len(), Relaxed);
        }
        let looping = self.shared.looping.load(Relaxed);
        for frame in data.chunks_mut(channels.max(1)) {
            let len = self.current.len();
            if self.pos >= len {
                self.previous = None; // the Player still holds it: refcount only
                if looping && len > 0 {
                    self.pos = 0;
                } else {
                    frame.fill(T::EQUILIBRIUM);
                    self.shared.finished.store(true, Relaxed);
                    continue;
                }
            }
            let mut v = self.current[self.pos];
            if let Some(prev) = &self.previous {
                let g = self.fade as f32 / FADE as f32;
                let old = prev.get(self.pos).copied().unwrap_or(0.0);
                v = v * g + old * (1.0 - g);
                self.fade += 1;
                if self.fade >= FADE {
                    // Not the last reference (the Player holds one), so nothing is freed here.
                    self.previous = None;
                }
            }
            frame.fill(T::from_sample(v));
            self.pos += 1;
            self.shared.finished.store(false, Relaxed);
        }
        self.shared.position.store(self.pos, Relaxed);
    }
}

/// Plays 48 kHz mono audio to an output device. Dropping it stops playback.
pub struct Player {
    // Field order is drop order: stop the stream (and drop the callback's buffers) first.
    _stream: Stream,
    switch_tx: Mutex<Producer<Buffer>>,
    /// Every buffer handed to the callback, so the callback never frees one.
    held: Mutex<Vec<Buffer>>,
    shared: Arc<Shared>,
    /// The output device's name.
    pub device_name: String,
}

impl Player {
    /// Starts playing `audio` (48 kHz mono) on the output whose name contains `output` (any case), or the
    /// one Windows plays through for `None`, or if there is no such device.
    pub fn play(audio: Buffer, output: Option<&str>) -> Result<Player> {
        let host = cpal::default_host();
        let device = find_listening_device(&host, output)?;
        let device_name = device.name().unwrap_or_else(|_| "<unnamed>".into());
        let supported = pick_config(&device, false)?;
        let config: StreamConfig = supported.config();
        let (switch_tx, incoming) = RingBuffer::new(SWITCH_QUEUE);
        let shared = Arc::new(Shared::default());
        let head = Playhead::new(audio.clone(), incoming, shared.clone());
        let stream = match supported.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, &config, head)?,
            SampleFormat::I16 => build::<i16>(&device, &config, head)?,
            SampleFormat::I32 => build::<i32>(&device, &config, head)?,
            f => return Err(format!("unsupported output sample format {f}").into()),
        };
        stream.play()?;
        Ok(Player {
            _stream: stream,
            switch_tx: Mutex::new(switch_tx),
            held: Mutex::new(vec![audio]),
            shared,
            device_name,
        })
    }

    /// Switches to `other` at the current position (5 ms crossfade). If `other` is shorter than the
    /// playhead, playback ends (or loops to the start, if looping).
    pub fn switch(&self, other: Buffer) {
        if let Ok(mut held) = self.held.lock() {
            if !held.iter().any(|b| Arc::ptr_eq(b, &other)) {
                held.push(other.clone());
            }
        }
        if let Ok(mut tx) = self.switch_tx.lock() {
            let _ = tx.push(other);
        }
    }

    /// Playhead in samples (48 kHz).
    pub fn position(&self) -> usize {
        self.shared.position.load(Relaxed)
    }

    /// Playhead in seconds.
    pub fn position_secs(&self) -> f32 {
        self.position() as f32 / SAMPLE_RATE as f32
    }

    /// Length of the buffer now playing, in seconds.
    pub fn duration_secs(&self) -> f32 {
        self.shared.len.load(Relaxed) as f32 / SAMPLE_RATE as f32
    }

    /// Reached the end (and not looping).
    pub fn finished(&self) -> bool {
        self.shared.finished.load(Relaxed)
    }

    /// Start over at the end instead of stopping. Off by default.
    pub fn set_looping(&self, on: bool) {
        self.shared.looping.store(on, Relaxed);
    }
}

fn build<T>(device: &cpal::Device, config: &StreamConfig, mut head: Playhead) -> Result<Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let mut convert = Playback::new(config.sample_rate.0);
    let stream = device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| match &mut convert {
            None => head.render(data, channels),
            Some(c) => {
                for frame in data.chunks_exact_mut(channels.max(1)) {
                    frame.fill(T::from_sample(c.sample(|mono| head.render(mono, 1))));
                }
            }
        },
        |e| eprintln!("\npreview output error: {e}"),
        None,
    )?;
    Ok(stream)
}

// -------------------------------------------------------------------------------------------------
// A/B buffers

/// The two sides of the A/B toggle, the same length and aligned sample-for-sample.
#[derive(Debug, Clone)]
pub struct AbPair {
    /// The scan clip, gain-matched to `processed`.
    pub raw: Buffer,
    /// The clip through Cast, shifted back by the pipeline delay.
    pub processed: Buffer,
    /// How far the pipeline delayed the processed clip, in samples (removed above).
    pub delay_samples: usize,
    /// Gain applied to the raw clip to match loudness (lowered if it would have clipped).
    pub raw_gain_db: f32,
}

impl AbPair {
    /// Both sides at `target` LUFS (or as close as peaks at -1 dBFS allow), so pairs made with different
    /// settings can be compared with each other. Too quiet to measure: unchanged.
    pub fn leveled(self, target: f32) -> Self {
        let Some(now) = integrated_lufs(&self.processed) else { return self };
        let peak = self.raw.iter().chain(self.processed.iter()).fold(1e-9f32, |m, v| m.max(v.abs()));
        let g = 10f32.powf((target - now).min(-1.0 - 20.0 * peak.log10()) / 20.0);
        let scale = |b: &Buffer| Arc::new(b.iter().map(|v| v * g).collect::<Vec<f32>>());
        AbPair { raw: scale(&self.raw), processed: scale(&self.processed), ..self }
    }
}

/// Renders `raw` (48 kHz mono, e.g. the Mic Scan recording) with `params` through `engine` (the app uses
/// `EngineKind::DEFAULT`; `models` is the DeepFilterNet folder) and returns the aligned,
/// loudness-matched A/B pair. Offline: takes about 0.1-0.3 s per second of audio with dfn3.
pub fn ab_buffers(raw: &[f32], params: &ChainParams, engine: EngineKind, models: &Path) -> Result<AbPair> {
    let mut renderer = Renderer::new(engine, models, params)?;
    let processed = renderer.process(raw);
    let nominal = (renderer.nominal_latency_ms() * SAMPLE_RATE as f32 / 1000.0).round() as usize;
    Ok(align_and_match(raw, &processed, nominal))
}

/// Aligns `processed` to `raw` and gain-matches `raw` to it. The delay is measured by cross-correlation
/// and trusted if it's within 10 ms of `nominal_delay` (heavy denoising can fool the correlation);
/// otherwise `nominal_delay` is used. Raw gets `LUFS(processed) - LUFS(raw)`, capped so its peak stays
/// at or under -1 dBFS; 0 dB if either clip is too quiet to measure.
pub fn align_and_match(raw: &[f32], processed: &[f32], nominal_delay: usize) -> AbPair {
    const TOLERANCE: usize = SAMPLE_RATE as usize / 100;
    let measured = estimate_delay(raw, processed, nominal_delay + 2 * TOLERANCE);
    let delay = if measured.abs_diff(nominal_delay) <= TOLERANCE { measured } else { nominal_delay };

    let mut aligned: Vec<f32> = processed.get(delay..).unwrap_or(&[]).to_vec();
    aligned.resize(raw.len(), 0.0);

    let mut gain_db = match (integrated_lufs(raw), integrated_lufs(&aligned)) {
        (Some(r), Some(p)) => p - r,
        _ => 0.0,
    };
    let peak = raw.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak > 0.0 {
        let headroom_db = -1.0 - 20.0 * peak.log10();
        gain_db = gain_db.min(headroom_db);
    }
    let g = 10f32.powf(gain_db / 20.0);
    let matched: Vec<f32> = raw.iter().map(|v| v * g).collect();

    AbPair { raw: Arc::new(matched), processed: Arc::new(aligned), delay_samples: delay, raw_gain_db: gain_db }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buf(v: Vec<f32>) -> Buffer {
        Arc::new(v)
    }

    fn head(audio: Vec<f32>) -> (Playhead, Producer<Buffer>, Arc<Shared>) {
        let (tx, rx) = RingBuffer::new(SWITCH_QUEUE);
        let shared = Arc::new(Shared::default());
        (Playhead::new(buf(audio), rx, shared.clone()), tx, shared)
    }

    /// Deterministic noise-ish "speech" with pauses, so LUFS gating and correlation have something to do.
    fn signal(n: usize) -> Vec<f32> {
        let mut x = 0x1234_5678u32;
        (0..n)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                let noise = (x as f32 / u32::MAX as f32) * 2.0 - 1.0;
                let envelope = if (i / 9600) % 3 == 2 { 0.02 } else { 1.0 }; // 200 ms pauses
                0.2 * noise * envelope
            })
            .collect()
    }

    #[test]
    fn plays_mono_to_every_channel_then_finishes() {
        let (mut h, _tx, shared) = head(vec![0.1, 0.2, 0.3]);
        let mut out = [9.0f32; 8]; // 4 stereo frames
        h.render(&mut out, 2);
        assert_eq!(out, [0.1, 0.1, 0.2, 0.2, 0.3, 0.3, 0.0, 0.0]);
        assert!(shared.finished.load(Relaxed));
        assert_eq!(shared.position.load(Relaxed), 3);
    }

    #[test]
    fn integer_output_formats() {
        let (mut h, _tx, _) = head(vec![0.5, -0.5]);
        let mut out = [0i16; 2];
        h.render(&mut out, 1);
        assert!(out[0] > 16000 && out[1] < -16000);
    }

    #[test]
    fn switch_keeps_the_position_and_crossfades() {
        let n = 2000;
        let (mut h, mut tx, shared) = head(vec![1.0; n]);
        let mut out = vec![0.0f32; 500];
        h.render(&mut out, 1);
        assert_eq!(shared.position.load(Relaxed), 500);

        tx.push(buf(vec![-1.0; n])).unwrap();
        let mut out = vec![0.0f32; 500];
        h.render(&mut out, 1);
        assert_eq!(shared.position.load(Relaxed), 1000, "switching doesn't move the playhead");
        assert!((out[0] - 1.0).abs() < 0.01, "fade starts from the old buffer");
        assert!(out.windows(2).take(FADE).all(|w| w[1] <= w[0] + 1e-6), "monotonic crossfade, no jump");
        assert!(out[FADE..].iter().all(|&v| v == -1.0), "then only the new buffer");
    }

    #[test]
    fn rapid_switches_take_the_newest() {
        let (mut h, mut tx, _) = head(vec![0.0; 1000]);
        let (a, b) = (buf(vec![0.25; 1000]), buf(vec![0.75; 1000]));
        tx.push(a.clone()).unwrap();
        tx.push(b.clone()).unwrap();
        tx.push(a).unwrap();
        tx.push(b).unwrap();
        let mut out = vec![0.0f32; 600];
        h.render(&mut out, 1);
        assert_eq!(*out.last().unwrap(), 0.75);
    }

    #[test]
    fn shorter_buffer_ends_or_loops() {
        let (mut h, mut tx, shared) = head(vec![0.5; 1000]);
        let mut out = vec![0.0f32; 800];
        h.render(&mut out, 1);
        tx.push(buf(vec![0.25; 400])).unwrap();
        h.render(&mut out, 1);
        assert!(shared.finished.load(Relaxed));
        assert_eq!(shared.len.load(Relaxed), 400);

        shared.looping.store(true, Relaxed);
        h.render(&mut out, 1);
        assert!(!shared.finished.load(Relaxed));
        assert_eq!(out[0], 0.25, "looped back to the start");
    }

    #[test]
    fn alignment_finds_the_delay_and_matches_loudness() {
        let raw = signal(3 * 48_000);
        let delay = 1440 + 37; // ~30 ms plus a bit
        let mut processed = vec![0.0f32; delay];
        processed.extend(raw.iter().map(|v| v * 0.5)); // 6 dB quieter
        processed.truncate(raw.len());

        let ab = align_and_match(&raw, &processed, 1440);
        assert_eq!(ab.delay_samples, delay);
        assert_eq!(ab.raw.len(), raw.len());
        assert_eq!(ab.processed.len(), raw.len());
        assert!((ab.raw_gain_db + 6.02).abs() < 0.1, "gain {}", ab.raw_gain_db);
        for i in (0..raw.len() - delay).step_by(997) {
            assert!((ab.processed[i] - raw[i] * 0.5).abs() < 1e-6);
            assert!((ab.raw[i] - ab.processed[i]).abs() < 5e-3);
        }
        assert!(ab.processed[raw.len() - delay..].iter().all(|&v| v == 0.0), "padded at the end");
    }

    #[test]
    fn gain_is_capped_to_avoid_clipping_and_silence_is_left_alone() {
        let raw = signal(2 * 48_000);
        let loud: Vec<f32> = raw.iter().map(|v| v * 8.0).collect();
        let ab = align_and_match(&raw, &loud, 0);
        let peak = ab.raw.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak <= 0.892, "peak {peak} must stay under -1 dBFS");
        assert!(ab.raw_gain_db < 18.0);

        let silent = vec![0.0f32; 48_000];
        let ab = align_and_match(&silent, &silent, 480);
        assert_eq!(ab.raw_gain_db, 0.0);
        assert_eq!(ab.delay_samples, 480);
    }

    #[test]
    fn pairs_are_leveled_to_the_same_loudness_without_clipping() {
        let raw = signal(3 * 48_000);
        for gain in [0.1, 2.0] {
            let styled: Vec<f32> = raw.iter().map(|v| v * gain).collect();
            let ab = align_and_match(&raw, &styled, 0).leveled(-20.0);
            assert!((integrated_lufs(&ab.processed).unwrap() + 20.0).abs() < 0.2);
            assert!((integrated_lufs(&ab.raw).unwrap() + 20.0).abs() < 0.2);
        }
        let ab = align_and_match(&raw, &raw, 0).leveled(0.0);
        assert!(ab.processed.iter().all(|v| v.abs() <= 0.892));
        let silent = align_and_match(&[0.0; 48_000], &[0.0; 48_000], 0).leveled(-20.0);
        assert!(silent.raw.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn renders_an_ab_pair_offline() {
        // Engine off + "off" preset = pure chain delay: after alignment, processed == raw.
        let raw = signal(2 * 48_000);
        let ab = ab_buffers(&raw, &ChainParams::preset("off").unwrap(), EngineKind::Off, Path::new(".")).unwrap();
        let d = (crate::dsp::chain::CHAIN_LATENCY_MS * 48.0).round() as usize;
        assert_eq!(ab.delay_samples, d);
        assert!(ab.raw_gain_db.abs() < 0.1);
        for i in (0..raw.len() - d).step_by(501) {
            assert!((ab.processed[i] - raw[i]).abs() < 1e-4);
        }
    }

    #[test]
    fn missing_headphones_mean_the_normal_output_or_a_clear_error() {
        let audio = buf(vec![0.0; 4800]);
        match Player::play(audio.clone(), Some("no such output 7f3a")) {
            Ok(p) => assert!(!p.device_name.to_lowercase().contains("cable"), "never the mic's cable"),
            Err(e) => assert!(!e.to_string().is_empty()), // a PC without sound
        }
        // The default output may or may not exist here (CI has none); either way, no panic.
        if let Ok(p) = Player::play(audio, None) {
            p.switch(buf(vec![0.0; 4800]));
            let _ = p.position();
        }
    }
}
