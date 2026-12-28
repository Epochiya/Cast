use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::ai::{self, AiReceiver, AiSender, AiThread, Block, FALLBACK_AFTER};
use crate::bypass::Tail;
use crate::convert::{Playback, Recording};
use crate::devices::{find_device, pick_config};
use crate::dsp::chain::{self, ChainControl, PreChain};
use crate::idle::FloorTracker;
use crate::monitor::{self, MonitorConfig, MonitorControl, MonitorTap};
use crate::seam::{self, DelayLine, SEAM};
use crate::{ChainParams, EngineKind, Processor, Result, Stats, BLOCK_SIZE, SAMPLE_RATE};

/// Raw blocks queued between mic and output: 640 ms of slack.
const RAW_QUEUE_BLOCKS: usize = 64;

/// What the mic side queues for the output side.
struct MicBlock {
    /// After the pre-AI chain; the same block the AI gets.
    block: Block,
    /// The raw mic, for bypass and the noise meter.
    mic: [f32; BLOCK_SIZE],
    /// Background only, no voice.
    quiet: bool,
}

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
    /// `None` while there is no mic to open (`reopen_input`).
    input: Option<Stream>,
    _output: Stream,
    /// The headphone monitor stream (control side).
    monitor: Mutex<MonitorControl>,
    ai: Option<AiThread>,
    chain: Mutex<ChainControl>,
    /// The settings in use, for a mic that comes back.
    params: Mutex<ChainParams>,
    pub stats: Arc<Stats>,
    pub input_name: String,
    pub output_name: String,
    pub input_format: String,
    pub output_format: String,
    /// Where a closing mic stream leaves its `InputSink`, for the next one.
    home: mpsc::Sender<InputSink>,
    parked: mpsc::Receiver<InputSink>,
}

impl Engine {
    /// Apply new chain settings while running. Picked up at the next 10 ms block.
    pub fn set_params(&self, params: &ChainParams) {
        self.stats.room_floor_db.store(params.room.floor_dbfs.unwrap_or(0.0));
        if let Ok(mut p) = self.params.lock() {
            *p = *params;
        }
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

    /// Send the raw mic instead of Cast's processing, delayed to match, with a 10 ms crossfade.
    /// Mute still wins. Lock-free; safe to call from any thread.
    pub fn set_bypass(&self, on: bool) {
        self.stats.bypassed.store(on, Relaxed);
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

    /// Open the mic again, or another one, while everything else keeps running: after it was unplugged
    /// and came back, or when the Windows default changed. Until this succeeds the output plays
    /// silence. On an error nothing is lost: call it again later.
    pub fn reopen_input(&mut self, input: Option<&str>) -> Result<()> {
        let device = find_device(&cpal::default_host(), input, true)?;
        let name = device.name()?;
        if name == self.output_name {
            return Err("input and output are the same device".into());
        }
        pick_config(&device, true)?; // usable at all? If not, keep what is running
        self.input = None; // the old stream gives the mic side back
        let mut sink = self.parked.recv_timeout(Duration::from_secs(2)).map_err(|_| "the old mic stream didn't close")?;
        let params = *self.params.lock().map_err(|_| "settings poisoned")?;
        sink.restart(name != self.input_name, &params);
        self.stats.input_error.store(false, Relaxed);
        let (stream, format) = open_input(&device, sink, &self.home)?;
        stream.play()?;
        self.input = Some(stream);
        self.input_name = name;
        self.input_format = format;
        Ok(())
    }

    /// The mic stream stopped with an error (unplugged, or its format changed) since the last call.
    pub fn take_input_error(&self) -> bool {
        self.stats.input_error.swap(false, Relaxed)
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

        let out_sc = pick_config(&output, false)?;
        let out_cfg: StreamConfig = out_sc.config();

        let stats = Arc::new(Stats::default());
        stats.room_floor_db.store(params.room.floor_dbfs.unwrap_or(0.0));
        let (raw_tx, raw_rx) = RingBuffer::<MicBlock>::new(RAW_QUEUE_BLOCKS);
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

        let (home, parked) = mpsc::channel();
        let (input_stream, input_format) = open_input(&input, sink, &home)?;
        let output_stream = match out_sc.sample_format() {
            SampleFormat::F32 => build_output::<f32, _>(&output, &out_cfg, source)?,
            SampleFormat::I16 => build_output::<i16, _>(&output, &out_cfg, source)?,
            SampleFormat::I32 => build_output::<i32, _>(&output, &out_cfg, source)?,
            f => return Err(format!("unsupported output format {f}").into()),
        };

        output_stream.play()?;
        input_stream.play()?;

        Ok(Engine {
            input: Some(input_stream),
            _output: output_stream,
            monitor: Mutex::new(monitor),
            ai: ai_thread,
            chain: Mutex::new(control),
            params: Mutex::new(*params),
            stats,
            input_name,
            output_name,
            input_format,
            output_format: describe(&out_cfg, out_sc.sample_format()),
            home,
            parked,
        })
    }
}

/// Holds the mic side inside the capture callback and hands it back when that stream closes, so
/// another device can take over (`Engine::reopen_input`) without disturbing the AI or the output.
struct SinkGuard {
    sink: Option<InputSink>,
    home: mpsc::Sender<InputSink>,
}

impl Drop for SinkGuard {
    fn drop(&mut self) {
        // The stream is already closing here, so this is no longer an audio callback.
        if let Some(sink) = self.sink.take() {
            let _ = self.home.send(sink);
        }
    }
}

/// Capture stream on `device` feeding `sink`, and its format for display. Whatever goes wrong, the sink
/// ends up back in `home`.
fn open_input(device: &Device, sink: InputSink, home: &mpsc::Sender<InputSink>) -> Result<(Stream, String)> {
    let guard = SinkGuard { sink: Some(sink), home: home.clone() };
    let supported = pick_config(device, true)?;
    let config: StreamConfig = supported.config();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build_input::<f32>(device, &config, guard)?,
        SampleFormat::I16 => build_input::<i16>(device, &config, guard)?,
        SampleFormat::I32 => build_input::<i32>(device, &config, guard)?,
        f => return Err(format!("unsupported input format {f}").into()),
    };
    Ok((stream, describe(&config, supported.sample_format())))
}

fn describe(c: &StreamConfig, f: SampleFormat) -> String {
    format!("{} Hz, {} ch, {f}", c.sample_rate.0, c.channels)
}

fn build_input<T>(device: &Device, config: &StreamConfig, mut guard: SinkGuard) -> Result<Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let Some(stats) = guard.sink.as_ref().map(|s| s.stats.clone()) else { return Err("no mic side to run".into()) };
    let mut convert = Recording::new(config.sample_rate.0);
    let scale = 1.0 / channels as f32;
    let stream = device.build_input_stream(
        config,
        move |data: &[T], info: &cpal::InputCallbackInfo| {
            let Some(sink) = guard.sink.as_mut() else { return };
            let ts = info.timestamp();
            if let Some(d) = ts.callback.duration_since(&ts.capture) {
                sink.stats.input_latency_us.store(d.as_micros() as u32, Relaxed);
            }
            match &mut convert {
                None => sink.write_interleaved(data, channels),
                Some(c) => {
                    for frame in data.chunks_exact(channels) {
                        let mono = frame.iter().map(|&x| f32::from_sample(x)).sum::<f32>() * scale;
                        c.push(mono, |s| sink.write_interleaved::<f32>(&[s], 1));
                    }
                }
            }
        },
        move |e| {
            eprintln!("\ninput stream error: {e}");
            stats.input_error.store(true, Relaxed);
        },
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
    let mut convert = Playback::new(config.sample_rate.0);
    let stream = device.build_output_stream(
        config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            let ts = info.timestamp();
            if let Some(d) = ts.playback.duration_since(&ts.callback) {
                source.stats.output_latency_us.store(d.as_micros() as u32, Relaxed);
            }
            match &mut convert {
                None => source.render(data, channels),
                Some(c) => {
                    for frame in data.chunks_exact_mut(channels) {
                        frame.fill(T::from_sample(c.sample(|mono| source.render(mono, 1))));
                    }
                }
            }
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
    raw_tx: Producer<MicBlock>,
    ai_tx: Option<AiSender>,
    stats: Arc<Stats>,
    /// Auto-adapt: the room's noise floor vs the preset's scan (idle.rs). Raw blocks, before gain.
    room: FloorTracker,
    /// The last block, for a mic that comes back: it doesn't follow on from it.
    last: [f32; BLOCK_SIZE],
    resumed: bool,
}

impl InputSink {
    fn new(raw_tx: Producer<MicBlock>, ai_tx: Option<AiSender>, pre: Option<PreChain>, stats: Arc<Stats>) -> Self {
        Self { block: [0.0; BLOCK_SIZE], fill: 0, seq: 0, pre, raw_tx, ai_tx, stats, room: FloorTracker::new(), last: [0.0; BLOCK_SIZE], resumed: false }
    }

    /// Before a new stream takes over: drop the half block of the old one. Another mic (`changed`) has its
    /// own background level.
    fn restart(&mut self, changed: bool, params: &ChainParams) {
        self.fill = 0;
        self.resumed = true;
        if let Some(pre) = &mut self.pre {
            pre.resync(params);
        }
        if changed {
            self.room = FloorTracker::new();
        }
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
        if std::mem::take(&mut self.resumed) {
            seam::splice(&self.last, &mut self.block);
        }
        self.last = self.block;
        let floor = self.stats.room_floor_db.load();
        self.room.set_preset_floor((floor != 0.0).then_some(floor));
        let env = self.room.update(&self.block);
        self.stats.env_changed.store(env.changed, Relaxed);
        self.stats.env_floor_db.store(env.floor_db.unwrap_or(0.0));
        self.stats.env_baseline_db.store(env.baseline_db.unwrap_or(0.0));
        let mic = self.block;
        if let Some(pre) = &mut self.pre {
            pre.process(&mut self.block);
        }
        let block = Block { seq: self.seq, data: self.block };
        self.seq += 1;
        if let Some(ai) = &mut self.ai_tx {
            ai.send(block, &self.stats);
        }
        if self.raw_tx.push(MicBlock { block, mic, quiet: env.quiet }).is_err() {
            self.stats.overruns.fetch_add(1, Relaxed);
        }
    }
}

/// Output side: keep about `target` samples queued, and when each block is due play the AI's
/// version if it is ready, otherwise the raw block (the watchdog: never silent, never waiting).
struct OutputSource<P> {
    raw_rx: Consumer<MicBlock>,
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
    /// Blocks to leave out at the next block, to catch up with the mic's clock.
    skip: usize,
    /// What went into the processor last.
    last_in: [f32; BLOCK_SIZE],
    /// Number of the block that would follow on from `last_in`.
    next_seq: u64,
    /// The mic is standing in for the AI, delayed by `ai_delay` like the AI's answers.
    on_raw: bool,
    raw_line: DelayLine,
    ai_delay: usize,
    /// Samples of silence since running dry, and of sound since then: for the fades (up to `SEAM`).
    since_dry: usize,
    /// What was played before running dry.
    last_out: [f32; BLOCK_SIZE],
    since_back: usize,
    /// Mute / push-to-talk gain.
    fade: Fade,
    /// Noise meters and bypass.
    tail: Tail,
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
    fn new(raw_rx: Consumer<MicBlock>, ai: Option<AiReceiver>, processor: P, stats: Arc<Stats>, target: usize) -> Self {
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
            skip: 0,
            last_in: [0.0; BLOCK_SIZE],
            next_seq: 0,
            on_raw: false,
            raw_line: DelayLine::new(),
            ai_delay: 0,
            since_dry: SEAM,
            last_out: [0.0; BLOCK_SIZE],
            since_back: 0,
            fade: Fade::default(),
            tail: Tail::new(),
            monitor: None,
        }
    }

    fn with_monitor(mut self, tap: MonitorTap) -> Self {
        self.monitor = Some(tap);
        self
    }

    /// Samples queued: what is left of the current block plus the raw blocks waiting to be played.
    fn queued(&self) -> usize {
        (BLOCK_SIZE - self.pos) + self.raw_rx.slots().saturating_sub(self.skip) * BLOCK_SIZE
    }

    fn render<T: Sample + FromSample<f32>>(&mut self, data: &mut [T], channels: usize) {
        let frames = data.len() / channels;

        // Mic clock running ahead: leave out whole blocks (10 ms each, crossfaded in `next_block`).
        // Later: resample instead.
        while self.queued() >= self.max_fill + frames + BLOCK_SIZE
            && self.queued() - BLOCK_SIZE >= self.target + frames
        {
            self.skip += 1;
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
                self.last_out = self.current;
                (self.since_dry, self.since_back) = (0, 0);
            }
            // After running dry: 5 ms of tail, also if the sound is back sooner.
            let mut s = seam::tail(&self.last_out, self.since_dry);
            self.since_dry = (self.since_dry + 1).min(SEAM);
            if !self.priming {
                s += self.current[self.pos] * seam::rise(self.since_back);
                self.pos += 1;
                self.since_back = (self.since_back + 1).min(SEAM);
            }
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
        let Ok(mut due) = self.raw_rx.pop() else { return false };
        // Catching up with the mic's clock: fade from the block that was due to the one after the skip.
        let mut from = None;
        while self.skip > 0 && self.raw_rx.slots() > 0 {
            self.skip -= 1;
            let left_out = self.best_version(&due.block, false);
            from.get_or_insert(left_out);
            self.tail.skip(&due.mic, self.stats.path_delay());
            match self.raw_rx.pop() {
                Ok(next) => due = next,
                Err(_) => break,
            }
        }
        self.skip = 0;
        let MicBlock { block: raw, mic, quiet } = due;
        let mut block = self.best_version(&raw, true);
        if let Some(from) = from {
            seam::crossfade(&from, &mut block);
        }

        let t = Instant::now();
        self.processor.process(&mut block);
        self.tail.process(&mut block, &mic, quiet, self.stats.path_delay(), &self.stats);
        self.stats.process_ns_max.fetch_max(t.elapsed().as_nanos() as u64, Relaxed);
        self.stats.blocks.fetch_add(1, Relaxed);
        self.current = block;
        self.pos = 0;
        true
    }

    /// The AI's version of `raw` if it is ready, else the mic at the same point in time. Changing between
    /// the two, and going on after a gap, is faded. `count`: a missing answer counts as late.
    fn best_version(&mut self, raw: &Block, count: bool) -> [f32; BLOCK_SIZE] {
        let mut block = raw.data;
        let was_raw = self.on_raw;
        // Blocks were lost on the way here (the queue was full).
        let mut broken = raw.seq != self.next_seq;
        self.next_seq = raw.seq + 1;
        if let Some(ai) = &mut self.ai {
            // While the mic is heard its delay must not change (the engine may fall back meanwhile).
            if !was_raw {
                self.ai_delay = self.stats.ai_delay();
            }
            let aligned = self.raw_line.next(&raw.data, self.ai_delay);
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
                    self.on_raw = false;
                    if was_raw {
                        seam::crossfade(&aligned, &mut block);
                    }
                }
                _ => {
                    // Not ready in time: the mic goes out.
                    block = aligned;
                    self.on_raw = true;
                    broken |= !was_raw;
                    if count {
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
        }
        if broken {
            seam::splice(&self.last_in, &mut block);
        }
        self.last_in = block;
        block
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
        let (tx, rx) = RingBuffer::<MicBlock>::new(RAW_QUEUE_BLOCKS);
        (InputSink::new(tx, None, None, stats.clone()), OutputSource::new(rx, None, processor, stats.clone(), target), stats)
    }

    fn ai_pipe(target: usize) -> (InputSink, OutputSource<Passthrough>, FakeAi, Arc<Stats>) {
        let stats = Arc::new(Stats::default());
        let (tx, rx) = RingBuffer::<MicBlock>::new(RAW_QUEUE_BLOCKS);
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

    /// Last sample of each block played: past any fade at its start.
    fn play_blocks<P: Processor>(source: &mut OutputSource<P>, blocks: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; blocks * BLOCK_SIZE];
        source.render(&mut out, 1);
        out.chunks(BLOCK_SIZE).map(|b| b[BLOCK_SIZE - 1]).collect()
    }

    #[test]
    fn downmixes_and_processes_at_the_output() {
        let (mut sink, mut source, stats) = pipe(BLOCK_SIZE, Gain(2.0));
        // Stereo 0.1 / 0.3 -> mono 0.2 -> gain 2 -> 0.4. 1.5 blocks in: one block queued.
        sink.write_interleaved(&[0.1f32, 0.3].repeat(BLOCK_SIZE * 3 / 2), 2);
        assert_eq!(source.raw_rx.slots(), 1);

        let mut out = vec![0.0f32; BLOCK_SIZE * 2];
        source.render(&mut out, 2);
        assert!(out[2 * SEAM..].iter().all(|&s| (s - 0.4).abs() < 1e-6), "after the fade in");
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

    #[test]
    fn bypass_plays_the_raw_mic_and_mute_still_wins() {
        let (mut sink, mut source, stats) = pipe(BLOCK_SIZE, Gain(3.0));
        stats.bypassed.store(true, Relaxed);
        let mut out = vec![0.0f32; 4 * BLOCK_SIZE];
        for _ in 0..4 {
            capture(&mut sink, 0..1, 0.25);
        }
        source.render(&mut out, 1);
        assert_eq!(out[4 * BLOCK_SIZE - 1], 0.25, "the mic, not the 3x processed signal");
        assert!(stats.snapshot().bypassed);

        stats.muted.store(true, Relaxed);
        for _ in 0..2 {
            capture(&mut sink, 0..1, 0.25);
        }
        let mut out = vec![1.0f32; 2 * BLOCK_SIZE];
        source.render(&mut out, 1);
        assert!(out[BLOCK_SIZE..].iter().all(|&s| s == 0.0), "muted even while bypassed");
    }

    #[test]
    fn closing_the_mic_plays_silence_and_a_new_one_carries_on() {
        let (sink, mut source, stats) = pipe(BLOCK_SIZE, Passthrough);
        let (home, parked) = mpsc::channel();
        let mut guard = SinkGuard { sink: Some(sink), home: home.clone() };
        capture(guard.sink.as_mut().unwrap(), 0..2, 1.0);
        // Half a block is left over when the mic is pulled out.
        guard.sink.as_mut().unwrap().write_interleaved(&[9.0f32; BLOCK_SIZE / 2], 1);
        assert_eq!(play_blocks(&mut source, 2), vec![1.0, 2.0]);
        drop(guard);

        // Gone: silence, however long it takes, counted once.
        assert_eq!(play_blocks(&mut source, 50), vec![0.0; 50]);
        assert_eq!(stats.underruns.load(Relaxed), 1);

        // Back: the same mic side goes into the new stream.
        let mut sink = parked.try_recv().expect("handed back");
        sink.restart(false, &ChainParams::default());
        let mut guard = SinkGuard { sink: Some(sink), home };
        capture(guard.sink.as_mut().unwrap(), 5..7, 0.0);
        assert_eq!(play_blocks(&mut source, 2), vec![5.0, 6.0], "no leftover from before");
    }

    // ---------- no clicks when the audio is interrupted ----------

    /// A smooth 205 Hz tone: neighbouring samples are at most 0.0135 apart.
    fn tone(i: usize) -> f32 {
        0.5 * (std::f32::consts::TAU * 205.0 * i as f32 / SAMPLE_RATE as f32).sin()
    }

    /// Feeds whole blocks of the tone, starting at block `from`.
    fn hum_into(sink: &mut InputSink, from: usize, blocks: usize) {
        let x: Vec<f32> = (from * BLOCK_SIZE..(from + blocks) * BLOCK_SIZE).map(tone).collect();
        sink.write_interleaved(&x, 1);
    }

    fn play<P: Processor>(source: &mut OutputSource<P>, samples: usize, out: &mut Vec<f32>) {
        let mut data = vec![0.0f32; samples];
        source.render(&mut data, 1);
        out.extend(data);
    }

    /// Largest jump between neighbouring samples, and where. The tone's own is 0.0135; a 5 ms fade adds
    /// up to 0.004. A click is far more.
    fn largest_step(out: &[f32]) -> (f32, usize) {
        out.windows(2).enumerate().map(|(i, w)| ((w[1] - w[0]).abs(), i)).fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a })
    }

    /// Runs dry in the middle of the tone, and carries on where it stopped.
    fn dropout<P: Processor>(processor: P) -> Vec<f32> {
        let (mut sink, mut source, stats) = pipe(BLOCK_SIZE, processor);
        let mut out = Vec::new();
        hum_into(&mut sink, 0, 3);
        play(&mut source, 5 * BLOCK_SIZE, &mut out);
        hum_into(&mut sink, 3, 3);
        play(&mut source, 3 * BLOCK_SIZE, &mut out); // empty exactly at the end of a callback
        play(&mut source, BLOCK_SIZE, &mut out);
        assert_eq!(stats.underruns.load(Relaxed), 2);
        out
    }

    #[test]
    fn a_dropout_does_not_click() {
        let (step, at) = largest_step(&dropout(Passthrough));
        println!("dropout: largest step {step:.4} at {at}");
        assert!(step < 0.02, "{step} at sample {at}");
        // The same through the real chain, whose limiter still holds 5 ms from before the gap.
        let (_, post, _control) = chain::build(&ChainParams::preset("off").unwrap(), Arc::new(Stats::default()));
        let (step, at) = largest_step(&dropout(post));
        println!("dropout, real chain: largest step {step:.4} at {at}");
        assert!(step < 0.02, "real chain: {step} at sample {at}");
    }

    #[test]
    fn a_drift_correction_does_not_click() {
        let (mut sink, mut source, stats) = pipe(BLOCK_SIZE, Passthrough);
        let mut out = Vec::new();
        hum_into(&mut sink, 0, 2);
        play(&mut source, BLOCK_SIZE + 100, &mut out);
        hum_into(&mut sink, 2, 9); // the mic ran ahead
        play(&mut source, 4 * BLOCK_SIZE, &mut out);
        assert!(stats.drift_drops.load(Relaxed) > 0);
        let (step, at) = largest_step(&out);
        println!("drift correction: largest step {step:.4} at {at}");
        assert!(step < 0.02, "{step} at sample {at}");
    }

    #[test]
    fn late_ai_blocks_do_not_click_or_jump_in_time() {
        const DELAY: usize = 1440; // dfn3
        let (mut sink, mut source, mut ai, stats) = ai_pipe(BLOCK_SIZE);
        stats.set_engine(EngineKind::DeepFilter);
        let mut out = Vec::new();
        for n in 0..30usize {
            hum_into(&mut sink, n, 1);
            let mut b = ai.inbox.pop().unwrap();
            // A model that changes nothing but, like dfn3, answers with what came in 30 ms earlier.
            b.data = std::array::from_fn(|i| (n * BLOCK_SIZE + i).checked_sub(DELAY).map_or(0.0, tone));
            if n != 12 && n != 20 && n != 21 {
                ai.outbox.push(b).unwrap();
            }
            play(&mut source, BLOCK_SIZE, &mut out);
        }
        assert_eq!(stats.ai_misses.load(Relaxed), 3);
        let (step, at) = largest_step(&out);
        println!("late AI: largest step {step:.4} at {at}");
        // In time: apart from 5 ms after each miss begins, the tone goes on as if nothing happened.
        let off = (DELAY + BLOCK_SIZE..out.len())
            .filter(|i| ![12, 20].iter().any(|n| (n * BLOCK_SIZE..n * BLOCK_SIZE + BLOCK_SIZE / 2).contains(i)))
            .map(|i| (out[i] - tone(i - DELAY)).abs())
            .fold(0.0, f32::max);
        println!("late AI: largest error against the undisturbed tone {off:.4}");
        assert!(step < 0.02, "{step} at sample {at}");
        assert!(off < 0.01, "{off}");
    }
}
