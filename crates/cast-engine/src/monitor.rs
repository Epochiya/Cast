//! Monitor: hear yourself processed, on a second output (headphones) at a sidetone level.
//!
//! The main output callback copies every sample it plays into a lock-free ring, and the monitor
//! stream's callback plays from that ring. Starting, stopping and switching devices happen on
//! the control thread: the ring's producer reaches the output callback through a small command
//! queue, and comes back through a second queue to be dropped on the control thread, so the
//! audio thread never allocates or frees.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Arc;

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::convert::Playback;
use crate::devices::{find_listening_device, pick_config};
use crate::{Result, BLOCK_SIZE};

/// Where and how loud to monitor.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorConfig {
    /// Part of the output device's name (e.g. your headphones), or empty for whatever Windows plays through.
    pub device: String,
    /// Sidetone level relative to what goes out, in dB (0 = same level). Clamped to -60..+12.
    pub level_db: f32,
}

/// Ring between the two outputs: 160 ms.
const RING: usize = 16 * BLOCK_SIZE;
/// The monitor plays once this much is queued (and again after running dry).
const TARGET: usize = 2 * BLOCK_SIZE;
/// Above this the main output's clock has run ahead: skip back to `TARGET`.
const HIGH: usize = 6 * BLOCK_SIZE;
/// Commands and returned rings in flight; the control thread drains returns before each send.
const QUEUE: usize = 8;

fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db.clamp(-60.0, 12.0) / 20.0)
}

/// Output-callback end: copies played samples to the monitor ring, if one is attached.
pub(crate) struct MonitorTap {
    cmd_rx: Consumer<Option<Producer<f32>>>,
    back_tx: Producer<Producer<f32>>,
    tx: Option<Producer<f32>>,
}

impl MonitorTap {
    /// Once per output callback: pick up a new ring, or a stop.
    pub(crate) fn poll(&mut self) {
        while let Ok(cmd) = self.cmd_rx.pop() {
            if let Some(old) = self.tx.take() {
                // Hand it back to be freed on the control thread. The queue has room: the
                // control thread empties it before every command it sends.
                let _ = self.back_tx.push(old);
            }
            self.tx = cmd;
        }
    }

    pub(crate) fn push(&mut self, s: f32) {
        if let Some(tx) = &mut self.tx {
            // Full = the monitor stopped draining (device gone); just drop the sample.
            let _ = tx.push(s);
        }
    }
}

/// Control-thread end: owns the monitor stream.
pub(crate) struct MonitorControl {
    cmd_tx: Producer<Option<Producer<f32>>>,
    back_rx: Consumer<Producer<f32>>,
    stream: Option<Stream>,
    /// Query the running stream was opened with, and the device's full name.
    query: String,
    name: String,
    level: Arc<AtomicU32>,
}

pub(crate) fn link() -> (MonitorControl, MonitorTap) {
    let (cmd_tx, cmd_rx) = RingBuffer::new(QUEUE);
    let (back_tx, back_rx) = RingBuffer::new(QUEUE);
    let control = MonitorControl {
        cmd_tx,
        back_rx,
        stream: None,
        query: String::new(),
        name: String::new(),
        level: Arc::new(AtomicU32::new(1f32.to_bits())),
    };
    (control, MonitorTap { cmd_rx, back_tx, tx: None })
}

impl MonitorControl {
    /// Start, switch, re-level or stop (`None`) the monitor. Same device = level change only.
    pub(crate) fn set(&mut self, config: Option<&MonitorConfig>) -> Result<()> {
        let Some(c) = config else {
            if self.stream.is_some() {
                self.attach(None)?;
            }
            self.stream = None;
            self.query.clear();
            self.name.clear();
            return Ok(());
        };
        self.level.store(db_to_gain(c.level_db).to_bits(), Relaxed);
        if self.stream.is_some() && self.query == c.device && !c.device.is_empty() {
            return Ok(());
        }
        let query = Some(c.device.as_str()).filter(|d| !d.is_empty());
        let device = find_listening_device(&cpal::default_host(), query)?;
        let name = device.name()?;
        if self.stream.is_some() && self.query == c.device && self.name == name {
            return Ok(()); // Windows still plays through the same one
        }
        let sc = pick_config(&device, false)?;
        let cfg: StreamConfig = sc.config();
        let (tx, rx) = RingBuffer::new(RING);
        let player = MonitorPlayer::new(rx, self.level.clone());
        let stream = match sc.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, &cfg, player)?,
            SampleFormat::I16 => build::<i16>(&device, &cfg, player)?,
            SampleFormat::I32 => build::<i32>(&device, &cfg, player)?,
            f => return Err(format!("unsupported monitor format {f}").into()),
        };
        stream.play()?;
        // Point the output at the new ring first, then drop the old stream.
        self.attach(Some(tx))?;
        self.stream = Some(stream);
        self.query = c.device.clone();
        self.name = name;
        Ok(())
    }

    /// Full name of the device being monitored on, if any.
    pub(crate) fn device_name(&self) -> Option<&str> {
        self.stream.as_ref().map(|_| self.name.as_str())
    }

    /// Attach a ring without a device (tests of the output side).
    #[cfg(test)]
    pub(crate) fn attach_for_test(&mut self, tx: Producer<f32>) {
        self.attach(Some(tx)).unwrap();
    }

    /// Send a ring (or none) to the output callback; free the rings it handed back.
    fn attach(&mut self, tx: Option<Producer<f32>>) -> Result<()> {
        while self.back_rx.pop().is_ok() {}
        self.cmd_tx.push(tx).map_err(|_| "monitor: the output is not taking commands (stopped?)")?;
        Ok(())
    }
}

fn build<T>(device: &cpal::Device, config: &StreamConfig, mut player: MonitorPlayer) -> Result<Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let mut convert = Playback::new(config.sample_rate.0);
    let stream = device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| match &mut convert {
            None => player.render(data, channels),
            Some(c) => {
                for frame in data.chunks_exact_mut(channels) {
                    frame.fill(T::from_sample(c.sample(|mono| player.render(mono, 1))));
                }
            }
        },
        |e| eprintln!("\nmonitor stream error: {e}"),
        None,
    )?;
    Ok(stream)
}

/// Monitor-callback end: plays the ring at the sidetone level.
struct MonitorPlayer {
    rx: Consumer<f32>,
    level: Arc<AtomicU32>,
    priming: bool,
}

impl MonitorPlayer {
    fn new(rx: Consumer<f32>, level: Arc<AtomicU32>) -> Self {
        Self { rx, level, priming: true }
    }

    fn render<T: Sample + FromSample<f32>>(&mut self, data: &mut [T], channels: usize) {
        let gain = f32::from_bits(self.level.load(Relaxed));
        let queued = self.rx.slots();
        if queued > HIGH {
            if let Ok(chunk) = self.rx.read_chunk(queued - TARGET) {
                chunk.commit_all();
            }
        }
        if self.priming && self.rx.slots() >= TARGET {
            self.priming = false;
        }
        for frame in data.chunks_exact_mut(channels) {
            let s = if self.priming {
                0.0
            } else if let Ok(s) = self.rx.pop() {
                s * gain
            } else {
                self.priming = true;
                0.0
            };
            frame.fill(T::from_sample(s));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tap_feeds_the_ring_once_attached_and_returns_it_on_stop() {
        let (mut control, mut tap) = link();
        tap.push(1.0); // nothing attached yet: dropped
        let (tx, mut rx) = RingBuffer::new(RING);
        control.attach(Some(tx)).unwrap();
        tap.poll();
        for i in 0..5 {
            tap.push(i as f32);
        }
        let got: Vec<f32> = std::iter::from_fn(|| rx.pop().ok()).collect();
        assert_eq!(got, [0.0, 1.0, 2.0, 3.0, 4.0]);

        control.attach(None).unwrap();
        tap.poll();
        tap.push(9.0);
        assert!(rx.pop().is_err(), "detached: nothing more arrives");
        assert_eq!(control.back_rx.slots(), 1, "the producer was handed back...");
        assert!(!rx.is_abandoned(), "...not dropped on the audio thread");
        control.attach(None).unwrap();
        assert_eq!(control.back_rx.slots(), 0);
        assert!(rx.is_abandoned(), "...but freed on the control thread");
    }

    #[test]
    fn player_primes_plays_at_level_and_reprimes_when_dry() {
        let (mut tx, rx) = RingBuffer::new(RING);
        let level = Arc::new(AtomicU32::new(db_to_gain(-6.0).to_bits()));
        let mut p = MonitorPlayer::new(rx, level);
        let mut out = vec![1.0f32; 2 * 10];
        for _ in 0..TARGET - 1 {
            tx.push(1.0).unwrap();
        }
        p.render(&mut out, 2);
        assert!(out.iter().all(|&s| s == 0.0), "priming until TARGET is queued");

        tx.push(1.0).unwrap();
        let mut out = vec![0.0f32; 2 * TARGET];
        p.render(&mut out, 2);
        let g = db_to_gain(-6.0);
        assert!(out.iter().all(|&s| (s - g).abs() < 1e-6), "both channels at -6 dB");

        let mut out = vec![1.0f32; 4];
        p.render(&mut out, 1);
        assert!(out.iter().all(|&s| s == 0.0) && p.priming, "ran dry: silence, priming again");
    }

    #[test]
    fn player_skips_ahead_when_the_ring_builds_up() {
        let (mut tx, rx) = RingBuffer::new(RING);
        let mut p = MonitorPlayer::new(rx, Arc::new(AtomicU32::new(1f32.to_bits())));
        for i in 0..HIGH + BLOCK_SIZE {
            tx.push(i as f32).unwrap();
        }
        let mut out = [0.0f32; 1];
        p.render(&mut out, 1);
        assert_eq!(out[0], (HIGH + BLOCK_SIZE - TARGET) as f32, "oldest audio skipped");
        assert_eq!(p.rx.slots(), TARGET - 1);
    }

    #[test]
    fn level_is_clamped() {
        assert!((db_to_gain(0.0) - 1.0).abs() < 1e-6);
        assert_eq!(db_to_gain(100.0), db_to_gain(12.0));
        assert_eq!(db_to_gain(-200.0), db_to_gain(-60.0));
    }
}
