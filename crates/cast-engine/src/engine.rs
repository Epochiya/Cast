use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::ai::{self, AiReceiver, AiSender, AiThread, Block, FALLBACK_AFTER};
use crate::devices::{find_device, pick_config};
use crate::dsp::chain::{self, ChainControl, PreChain};
use crate::idle::FloorTracker;
use crate::monitor::{self, MonitorConfig, MonitorControl, MonitorTap};
use crate::{ChainParams, EngineKind, Processor, Result, Stats, BLOCK_SIZE, SAMPLE_RATE};

/// Raw blocks queued between mic and output: 640 ms of slack.
const RAW_QUEUE_BLOCKS: usize = 64;

#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Substring of the mic's name; `None` = Windows default mic.
    pub input: Option<String>,
    /// Substring of the output's name (the virtual cable); `None` = Windows default output.
    pub output: Option<String>,
    /// Audio kept queued before the output. Covers mic/output callback jitter and the AI's
    /// processing time: a block the AI hasn't finished by then goes out raw.
    pub buffer_ms: u32,
    /// AI denoiser.
    pub engine: EngineKind,
    /// Folder holding the DeepFilterNet model files.
    pub models: PathBuf,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            input: None,
            output: None,
            buffer_ms: 20,
            engine: EngineKind::DeepFilter,
            models: PathBuf::from("models"),
        }
    }
}

/// A running engine. Audio stops when this is dropped.
pub struct Engine {
    // Field order is drop order: stop the audio callbacks first, then join the AI thread.
    _input: Stream,
    _output: Stream,
    /// The headphone monitor stream (control side).
    monitor: Mutex<MonitorControl>,
    ai: Option<AiThread>,
    chain: Mutex<ChainControl>,
    pub stats: Arc<Stats>,
    pub input_name: String,
    pub output_name: String,
    pub input_format: String,
    pub output_format: String,
}

impl Engine {
    /// Apply new chain settings while running. Picked up at the next 10 ms block.
    pub fn set_params(&self, params: &ChainParams) {
        self.stats.room_floor_db.store(params.room.floor_dbfs.unwrap_or(0.0));
        if let Ok(mut c) = self.chain.lock() {
            c.publish(params);
        }
        if let Some(ai) = &self.ai {
            ai.set_max_reduction(params.effective().denoise.max_reduction_db);
            ai.set_voices(params.voices.enabled);
            ai.set_idle(params.idle.enabled, params.idle.after_ms);
        }
    }

    /// Mute (or push-to-talk released): the output fades to silence over 10 ms, meters keep
    /// reading. Lock-free; safe to call from any thread, as often as a key repeats.
    pub fn set_muted(&self, muted: bool) {
        self.stats.muted.store(muted, Relaxed);
    }

    pub fn is_muted(&self) -> bool {
        self.stats.muted.load(Relaxed)
    }

    /// Start, re-level, switch or stop (`None`) monitoring yourself on a second output.
    /// Opens and closes the device here, on the calling thread, never on the audio threads.
    pub fn set_monitor(&self, config: Option<MonitorConfig>) -> Result<()> {
        let mut m = self.monitor.lock().map_err(|_| "monitor control poisoned")?;
        m.set(config.as_ref())
    }

    /// Full name of the device being monitored on, if the monitor is on.
    pub fn monitor_device(&self) -> Option<String> {
        self.monitor.lock().ok()?.device_name().map(str::to_string)
    }

    pub fn start(config: &EngineConfig, params: &ChainParams) -> Result<Engine> {
        let host = cpal::default_host();
        let input = find_device(&host, config.input.as_deref(), true)?;
        let output = find_device(&host, config.output.as_deref(), false)?;
        let input_name = input.name()?;
        let output_name = output.name()?;
        if input_name == output_name {
            return Err("input and output are the same device".into());
        }

        let in_sc = pick_config(&input, true)?;
        let out_sc = pick_config(&output, false)?;
        let in_cfg: StreamConfig = in_sc.config();
        let out_cfg: StreamConfig = out_sc.config();

        let stats = Arc::new(Stats::default());
        stats.room_floor_db.store(params.room.floor_dbfs.unwrap_or(0.0));
        let (raw_tx, raw_rx) = RingBuffer::<Block>::new(RAW_QUEUE_BLOCKS);
        let target = (config.buffer_ms as usize * SAMPLE_RATE as usize / 1000)
            .clamp(BLOCK_SIZE / 2, RAW_QUEUE_BLOCKS * BLOCK_SIZE / 4);

        let (ai_thread, ai_tx, ai_rx) = if config.engine == EngineKind::Off && !params.voices.enabled {
            stats.set_engine(EngineKind::Off);
            (None, None, None)
        } else {
            let reduction = params.effective().denoise.max_reduction_db;
            let voices = params.voices.enabled;
            let (t, s, r) = ai::start(config.engine, config.models.clone(), reduction, voices, stats.clone())?;
            t.set_idle(params.idle.enabled, params.idle.after_ms);
            (Some(t), Some(s), Some(r))
        };

        let (pre, post, control) = chain::build(params, stats.clone());
        let sink = InputSink::new(raw_tx, ai_tx, Some(pre), stats.clone());
        let (monitor, tap) = monitor::link();
        let source = OutputSource::new(raw_rx, ai_rx, post, stats.clone(), target).with_monitor(tap);

        let input_stream = match in_sc.sample_format() {
            SampleFormat::F32 => build_input::<f32>(&input, &in_cfg, sink)?,
            SampleFormat::I16 => build_input::<i16>(&input, &in_cfg, sink)?,
            SampleFormat::I32 => build_input::<i32>(&input, &in_cfg, sink)?,
            f => return Err(format!("unsupported input format {f}").into()),
        };
        let output_stream = match out_sc.sample_format() {
            SampleFormat::F32 => build_output::<f32, _>(&output, &out_cfg, source)?,
            SampleFormat::I16 => build_output::<i16, _>(&output, &out_cfg, source)?,
            SampleFormat::I32 => build_output::<i32, _>(&output, &out_cfg, source)?,
            f => return Err(format!("unsupported output format {f}").into()),
        };

        output_stream.play()?;
        input_stream.play()?;

        let fmt = |c: &StreamConfig, f: SampleFormat| format!("{} Hz, {} ch, {f}", c.sample_rate.0, c.channels);
        Ok(Engine {
            _input: input_stream,
            _output: output_stream,
            monitor: Mutex::new(monitor),
            ai: ai_thread,
            chain: Mutex::new(control),
            stats,
            input_name,
            output_name,
            input_format: fmt(&in_cfg, in_sc.sample_format()),
            output_format: fmt(&out_cfg, out_sc.sample_format()),
        })
    }
}

fn build_input<T>(device: &Device, config: &StreamConfig, mut sink: InputSink) -> Result<Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let stream = device.build_input_stream(
        config,
        move |data: &[T], info: &cpal::InputCallbackInfo| {
            let ts = info.timestamp();
            if let Some(d) = ts.callback.duration_since(&ts.capture) {
                sink.stats.input_latency_us.store(d.as_micros() as u32, Relaxed);
            }
            sink.write_interleaved(data, channels);
        },
        |e| eprintln!("\ninput stream error: {e}"),
        None,
    )?;
    Ok(stream)
}

fn build_output<T, P>(device: &Device, config: &StreamConfig, mut source: OutputSource<P>) -> Result<Stream>
where
    T: SizedSample + FromSample<f32>,
    P: Processor,
{
    let channels = config.channels as usize;
    let stream = device.build_output_stream(
        config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            let ts = info.timestamp();
            if let Some(d) = ts.playback.duration_since(&ts.callback) {
                source.stats.output_latency_us.store(d.as_micros() as u32, Relaxed);
            }
            source.render(data, channels);
        },
        |e| eprintln!("\noutput stream error: {e}"),
        None,
    )?;
    Ok(stream)
}

/// Mic side: downmix to mono, cut into numbered 10 ms blocks, run the pre-AI chain (input
/// gain), send each block to the output queue and the AI. No waiting on either.
struct InputSink {
    block: [f32; BLOCK_SIZE],
    fill: usize,
    seq: u64,
    pre: Option<PreChain>,
    raw_tx: Producer<Block>,
    ai_tx: Option<AiSender>,
    stats: Arc<Stats>,
    /// Auto-adapt: the room's noise floor vs the preset's scan (idle.rs). Raw blocks, before gain.
    room: FloorTracker,
}

impl InputSink {
    fn new(raw_tx: Producer<Block>, ai_tx: Option<AiSender>, pre: Option<PreChain>, stats: Arc<Stats>) -> Self {
        Self { block: [0.0; BLOCK_SIZE], fill: 0, seq: 0, pre, raw_tx, ai_tx, stats, room: FloorTracker::new() }
    }

    fn write_interleaved<T>(&mut self, data: &[T], channels: usize)
    where
        T: Sample,
        f32: FromSample<T>,
    {
        let mut peak = 0.0f32;
        let scale = 1.0 / channels as f32;
        for frame in data.chunks_exact(channels) {
            let s = frame.iter().map(|&x| f32::from_sample(x)).sum::<f32>() * scale;
            peak = peak.max(s.abs());
            self.block[self.fill] = s;
            self.fill += 1;
            if self.fill == BLOCK_SIZE {
                self.fill = 0;
                self.send_block();
            }
        }
        self.stats.in_peak.fetch_max(peak);
    }

    fn send_block(&mut self) {
        let floor = self.stats.room_floor_db.load();
        self.room.set_preset_floor((floor != 0.0).then_some(floor));
        let env = self.room.update(&self.block);
        self.stats.env_changed.store(env.changed, Relaxed);
        self.stats.env_floor_db.store(env.floor_db.unwrap_or(0.0));
        self.stats.env_baseline_db.store(env.baseline_db.unwrap_or(0.0));
        if let Some(pre) = &mut self.pre {
            pre.process(&mut self.block);
        }
        let block = Block { seq: self.seq, data: self.block };
        self.seq += 1;
        if let Some(ai) = &mut self.ai_tx {
            ai.send(block, &self.stats);
        }
        if self.raw_tx.push(block).is_err() {
            self.stats.overruns.fetch_add(1, Relaxed);
        }
    }
}

/// Output side: keep about `target` samples queued, and when each block is due play the AI's
/// version if it is ready, otherwise the raw block (the watchdog: never silent, never waiting).
struct OutputSource<P> {
    raw_rx: Consumer<Block>,
    ai: Option<AiReceiver>,
    /// Earliest AI result not yet matched to a raw block.
    pending: Option<Block>,
    processor: P,
    stats: Arc<Stats>,
    current: [f32; BLOCK_SIZE],
    /// Next sample of `current` to play; `BLOCK_SIZE` = need a new block.
    pos: usize,
    target: usize,
    /// Above this the mic clock has run ahead of the output clock: trim back to `target`.
    max_fill: usize,
    /// Playing silence until `target` samples are queued (at start and after running dry).
    priming: bool,
    late_in_row: u32,
    /// Mute / push-to-talk gain.
    fade: Fade,
    /// Copies what is played to the monitor (headphones), when one is on.
    monitor: Option<MonitorTap>,
}

/// Samples a mute or unmute takes (10 ms): a ramp, not a click.
const FADE_SAMPLES: usize = BLOCK_SIZE;

/// Output gain that ramps linearly to 0 (muted) or 1 over `FADE_SAMPLES`.
struct Fade {
    gain: f32,
}

impl Default for Fade {
    fn default() -> Self {
        Self { gain: 1.0 }
    }
}

impl Fade {
    fn next(&mut self, muted: bool) -> f32 {
        let step = 1.0 / FADE_SAMPLES as f32;
        self.gain = if muted { (self.gain - step).max(0.0) } else { (self.gain + step).min(1.0) };
        self.gain
    }
}

impl<P: Processor> OutputSource<P> {
    fn new(raw_rx: Consumer<Block>, ai: Option<AiReceiver>, processor: P, stats: Arc<Stats>, target: usize) -> Self {
        Self {
            raw_rx,
            ai,
            pending: None,
            processor,
            stats,
            current: [0.0; BLOCK_SIZE],
            pos: BLOCK_SIZE,
            target,
            max_fill: target + 3 * BLOCK_SIZE,
            priming: true,
            late_in_row: 0,
            fade: Fade::default(),
            monitor: None,
        }
    }

    fn with_monitor(mut self, tap: MonitorTap) -> Self {
        self.monitor = Some(tap);
        self
    }

    /// Samples queued: what is left of the current block plus whole raw blocks waiting.
    fn queued(&self) -> usize {
        (BLOCK_SIZE - self.pos) + self.raw_rx.slots() * BLOCK_SIZE
    }

    fn render<T: Sample + FromSample<f32>>(&mut self, data: &mut [T], channels: usize) {
        let frames = data.len() / channels;

        // Mic clock running ahead: drop whole blocks (a 10 ms skip). Later: resample instead.
        while self.queued() >= self.max_fill + frames + BLOCK_SIZE
            && self.queued() - BLOCK_SIZE >= self.target + frames
            && self.raw_rx.pop().is_ok()
        {
            self.stats.drift_drops.fetch_add(BLOCK_SIZE as u64, Relaxed);
        }
        self.stats.buffered.store(self.queued() as u32, Relaxed);

        if self.priming && self.queued() >= self.target {
            self.priming = false;
        }

        if let Some(m) = &mut self.monitor {
            m.poll();
        }
        let muted = self.stats.muted.load(Relaxed);

        let mut peak = 0.0f32;
        let mut ran_dry = false;
        for frame in data.chunks_exact_mut(channels) {
            if !self.priming && self.pos == BLOCK_SIZE && !self.next_block() {
                ran_dry = true;
                self.priming = true;
            }
            let s = if self.priming {
                0.0
            } else {
                let s = self.current[self.pos];
                self.pos += 1;
                s
            };
            // The meter reads the voice even while muted, so you can see you're talking.
            peak = peak.max(s.abs());
            let s = s * self.fade.next(muted);
            if let Some(m) = &mut self.monitor {
                m.push(s);
            }
            frame.fill(T::from_sample(s));
        }
        if ran_dry {
            self.stats.underruns.fetch_add(1, Relaxed);
        }
        self.stats.out_peak.fetch_max(peak);
    }

    /// Load the next due block into `current`. False if the mic has nothing queued.
    fn next_block(&mut self) -> bool {
        let Ok(raw) = self.raw_rx.pop() else { return false };
        let mut block = raw.data;

        if let Some(ai) = &mut self.ai {
            // Drop AI results for blocks that already went out raw.
            while self.pending.as_ref().is_none_or(|b| b.seq < raw.seq) {
                match ai.rx.pop() {
                    Ok(b) => self.pending = Some(b),
                    Err(_) => {
                        self.pending = None;
                        break;
                    }
                }
            }
            match &self.pending {
                Some(b) if b.seq == raw.seq => {
                    block = b.data;
                    self.pending = None;
                    self.late_in_row = 0;
                }
                _ => {
                    // Not ready in time: raw goes out.
                    self.stats.ai_misses.fetch_add(1, Relaxed);
                    self.late_in_row += 1;
                    if self.late_in_row >= FALLBACK_AFTER
                        && ai.can_fallback
                        && !ai.shared.fallback.swap(true, Relaxed)
                    {
                        self.stats.fallbacks.fetch_add(1, Relaxed);
                        self.stats.set_engine(EngineKind::RnNoise);
                    }
                }
            }
        }

        let t = Instant::now();
        self.processor.process(&mut block);
        self.stats.process_ns_max.fetch_max(t.elapsed().as_nanos() as u64, Relaxed);
        self.stats.blocks.fetch_add(1, Relaxed);
        self.current = block;
        self.pos = 0;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::testing::{fake, FakeAi};
    use crate::Passthrough;

    struct Gain(f32);
    impl Processor for Gain {
        fn process(&mut self, block: &mut [f32; BLOCK_SIZE]) {
            block.iter_mut().for_each(|s| *s *= self.0);
        }
    }

    fn pipe<P: Processor>(target: usize, processor: P) -> (InputSink, OutputSource<P>, Arc<Stats>) {
        let stats = Arc::new(Stats::default());
        let (tx, rx) = RingBuffer::<Block>::new(RAW_QUEUE_BLOCKS);
        (InputSink::new(tx, None, None, stats.clone()), OutputSource::new(rx, None, processor, stats.clone(), target), stats)
    }

    fn ai_pipe(target: usize) -> (InputSink, OutputSource<Passthrough>, FakeAi, Arc<Stats>) {
        let stats = Arc::new(Stats::default());
        let (tx, rx) = RingBuffer::<Block>::new(RAW_QUEUE_BLOCKS);
        let (sender, receiver, ai) = fake(true);
        let sink = InputSink::new(tx, Some(sender), None, stats.clone());
        let source = OutputSource::new(rx, Some(receiver), Passthrough, stats.clone(), target);
        (sink, source, ai, stats)
    }

    /// Mono blocks whose samples all equal the block number + `base`.
    fn capture(sink: &mut InputSink, blocks: std::ops::Range<u64>, base: f32) {
        for n in blocks {
            sink.write_interleaved(&[base + n as f32; BLOCK_SIZE], 1);
        }
    }

    /// First sample of each block played.
    fn play_blocks<P: Processor>(source: &mut OutputSource<P>, blocks: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; blocks * BLOCK_SIZE];
        source.render(&mut out, 1);
        out.chunks(BLOCK_SIZE).map(|b| b[0]).collect()
    }

    #[test]
    fn downmixes_and_processes_at_the_output() {
        let (mut sink, mut source, stats) = pipe(BLOCK_SIZE, Gain(2.0));
        // Stereo 0.1 / 0.3 -> mono 0.2 -> gain 2 -> 0.4. 1.5 blocks in: one block queued.
        sink.write_interleaved(&[0.1f32, 0.3].repeat(BLOCK_SIZE * 3 / 2), 2);
        assert_eq!(source.raw_rx.slots(), 1);

        let mut out = vec![0.0f32; BLOCK_SIZE * 2];
        source.render(&mut out, 2);
        assert!(out.iter().all(|&s| (s - 0.4).abs() < 1e-6));
        assert_eq!(stats.underruns.load(Relaxed), 0);
        let snap = stats.snapshot();
        assert!((snap.in_peak - 0.2).abs() < 1e-6);
        assert!((snap.out_peak - 0.4).abs() < 1e-6);
    }

    #[test]
    fn primes_with_silence_then_counts_underrun() {
        let (mut sink, mut source, stats) = pipe(2 * BLOCK_SIZE, Passthrough);
        capture(&mut sink, 0..1, 0.5);
        // One block queued, target is two: still priming, silence, no underrun.
        assert_eq!(play_blocks(&mut source, 1), vec![0.0]);
        assert_eq!(stats.underruns.load(Relaxed), 0);

        capture(&mut sink, 1..2, 0.5);
        assert_eq!(play_blocks(&mut source, 3), vec![0.5, 1.5, 0.0]);
        assert_eq!(stats.underruns.load(Relaxed), 1);
    }

    #[test]
    fn trims_buildup_from_clock_drift() {
        let (mut sink, mut source, stats) = pipe(BLOCK_SIZE, Passthrough);
        capture(&mut sink, 0..10, 0.0);
        let played = play_blocks(&mut source, 1);
        assert!(stats.drift_drops.load(Relaxed) > 0);
        assert!(played[0] > 0.0, "skipped the oldest blocks");
        assert!(source.queued() <= BLOCK_SIZE + 3 * BLOCK_SIZE + BLOCK_SIZE);
    }

    #[test]
    fn full_queue_drops_whole_blocks() {
        let (mut sink, source, stats) = pipe(BLOCK_SIZE, Passthrough);
        capture(&mut sink, 0..(RAW_QUEUE_BLOCKS as u64 + 2), 0.0);
        assert_eq!(stats.overruns.load(Relaxed), 2);
        assert_eq!(source.raw_rx.slots(), RAW_QUEUE_BLOCKS);
    }

    #[test]
    fn plays_ai_results_that_are_ready_in_time() {
        let (mut sink, mut source, mut ai, stats) = ai_pipe(BLOCK_SIZE);
        capture(&mut sink, 0..3, 0.0);
        ai.run(1000.0);
        assert_eq!(play_blocks(&mut source, 3), vec![1000.0, 1001.0, 1002.0]);
        assert_eq!(stats.ai_misses.load(Relaxed), 0);
    }

    #[test]
    fn late_ai_block_goes_out_raw_and_later_ones_resume() {
        let (mut sink, mut source, mut ai, stats) = ai_pipe(BLOCK_SIZE);
        capture(&mut sink, 0..2, 0.0);
        // Block 0 is due before the AI finishes it.
        assert_eq!(play_blocks(&mut source, 1), vec![0.0]);
        ai.run(1000.0); // results for 0 (now stale) and 1
        capture(&mut sink, 2..3, 0.0);
        ai.run(1000.0);
        assert_eq!(play_blocks(&mut source, 2), vec![1001.0, 1002.0]);
        assert_eq!(stats.ai_misses.load(Relaxed), 1);
        assert_eq!(stats.fallbacks.load(Relaxed), 0);
    }

    #[test]
    fn stalled_ai_never_silences_and_falls_back() {
        let (mut sink, mut source, mut ai, stats) = ai_pipe(BLOCK_SIZE);
        capture(&mut sink, 0..4, 0.0);
        ai.lose_all();
        assert_eq!(play_blocks(&mut source, 4), vec![0.0, 1.0, 2.0, 3.0]);
        assert_eq!(stats.ai_misses.load(Relaxed), 4);
        assert_eq!(stats.underruns.load(Relaxed), 0);
        assert!(source.ai.as_ref().unwrap().shared.fallback.load(Relaxed));
        assert_eq!(stats.fallbacks.load(Relaxed), 1);
        assert_eq!(stats.snapshot().engine, EngineKind::RnNoise);
    }

    #[test]
    fn fade_ramps_over_10_ms_without_steps() {
        let mut f = Fade::default();
        let down: Vec<f32> = (0..FADE_SAMPLES + 10).map(|_| f.next(true)).collect();
        assert!(down.windows(2).all(|w| w[1] <= w[0] && w[0] - w[1] <= 1.0 / FADE_SAMPLES as f32 + 1e-6));
        assert!(down[FADE_SAMPLES / 2] > 0.4 && down[FADE_SAMPLES / 2] < 0.6, "halfway at 5 ms");
        assert!(down[FADE_SAMPLES - 1] < 1e-4 && down[FADE_SAMPLES] == 0.0, "silent after 10 ms");
        let up: Vec<f32> = (0..FADE_SAMPLES + 1).map(|_| f.next(false)).collect();
        assert!(up[FADE_SAMPLES - 1] > 0.9999 && up[FADE_SAMPLES] == 1.0, "back after 10 ms");
        assert!(up.windows(2).all(|w| w[1] >= w[0]));
    }

    #[test]
    fn mute_silences_the_output_but_meters_keep_reading() {
        let (mut sink, mut source, stats) = pipe(BLOCK_SIZE, Passthrough);
        capture(&mut sink, 0..4, 0.5);
        stats.muted.store(true, Relaxed);
        let mut out = vec![1.0f32; 4 * BLOCK_SIZE];
        source.render(&mut out, 1);
        assert!(out[0] > 0.0 && out[0] < 0.5, "fades out, no click");
        assert!(out[BLOCK_SIZE..].iter().all(|&s| s == 0.0), "silent after the 10 ms fade");
        let snap = stats.snapshot();
        assert!(snap.muted);
        assert!((snap.out_peak - 3.5).abs() < 1e-6, "meter still sees the voice: {}", snap.out_peak);

        stats.muted.store(false, Relaxed);
        capture(&mut sink, 4..6, 0.5);
        let mut out = vec![0.0f32; 2 * BLOCK_SIZE];
        source.render(&mut out, 1);
        assert!(out[0] > 0.0 && out[0] < 4.5 * 0.01, "fades back in");
        assert_eq!(out[2 * BLOCK_SIZE - 1], 5.5, "fully back after 10 ms");
    }

    #[test]
    fn monitor_gets_exactly_what_is_played() {
        let (mut control, tap) = crate::monitor::link();
        let (mut sink, source, stats) = pipe(BLOCK_SIZE, Gain(2.0));
        let mut source = source.with_monitor(tap);
        let (tx, mut rx) = RingBuffer::new(4 * BLOCK_SIZE);
        control.attach_for_test(tx);
        capture(&mut sink, 0..2, 0.25);
        stats.muted.store(true, Relaxed);
        let mut out = vec![0.0f32; 2 * 2 * BLOCK_SIZE];
        source.render(&mut out, 2);
        let mono: Vec<f32> = out.chunks(2).map(|f| f[0]).collect();
        let heard: Vec<f32> = std::iter::from_fn(|| rx.pop().ok()).collect();
        assert_eq!(heard, mono, "one sample per frame, after mute");
    }
}
