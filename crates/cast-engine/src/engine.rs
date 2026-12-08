use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::Instant;

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::ai::{self, AiLink, AiThread};
use crate::devices::{find_device, pick_config};
use crate::{EngineKind, Processor, Result, Stats, BLOCK_SIZE, SAMPLE_RATE};

/// Half a second of slack between the input and output callbacks.
const RING_CAPACITY: usize = SAMPLE_RATE as usize / 2;

#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Substring of the mic's name; `None` = Windows default mic.
    pub input: Option<String>,
    /// Substring of the output's name (the virtual cable); `None` = Windows default output.
    pub output: Option<String>,
    /// Audio kept queued between mic and output to absorb callback jitter.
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
            engine: EngineKind::DeepFilterLl,
            models: PathBuf::from("models"),
        }
    }
}

/// A running engine. Audio stops when this is dropped.
pub struct Engine {
    // Field order is drop order: stop the audio callbacks first, then join the AI thread.
    _input: Stream,
    _output: Stream,
    _ai: Option<AiThread>,
    pub stats: Arc<Stats>,
    pub input_name: String,
    pub output_name: String,
    pub input_format: String,
    pub output_format: String,
}

impl Engine {
    pub fn start(config: &EngineConfig, processor: impl Processor) -> Result<Engine> {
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
        let (producer, consumer) = RingBuffer::<f32>::new(RING_CAPACITY);
        let target = (config.buffer_ms as usize * SAMPLE_RATE as usize / 1000).clamp(BLOCK_SIZE, RING_CAPACITY / 4);

        let (ai_thread, ai_link) = if config.engine == EngineKind::Off {
            stats.set_engine(EngineKind::Off);
            (None, None)
        } else {
            let (t, l) = ai::start(config.engine, config.models.clone(), stats.clone())?;
            (Some(t), Some(l))
        };

        let sink = InputSink::new(processor, producer, stats.clone(), ai_link);
        let source = OutputSource::new(consumer, stats.clone(), target);

        let input_stream = match in_sc.sample_format() {
            SampleFormat::F32 => build_input::<f32, _>(&input, &in_cfg, sink)?,
            SampleFormat::I16 => build_input::<i16, _>(&input, &in_cfg, sink)?,
            SampleFormat::I32 => build_input::<i32, _>(&input, &in_cfg, sink)?,
            f => return Err(format!("unsupported input format {f}").into()),
        };
        let output_stream = match out_sc.sample_format() {
            SampleFormat::F32 => build_output::<f32>(&output, &out_cfg, source)?,
            SampleFormat::I16 => build_output::<i16>(&output, &out_cfg, source)?,
            SampleFormat::I32 => build_output::<i32>(&output, &out_cfg, source)?,
            f => return Err(format!("unsupported output format {f}").into()),
        };

        output_stream.play()?;
        input_stream.play()?;

        let fmt = |c: &StreamConfig, f: SampleFormat| format!("{} Hz, {} ch, {f}", c.sample_rate.0, c.channels);
        Ok(Engine {
            _input: input_stream,
            _output: output_stream,
            _ai: ai_thread,
            stats,
            input_name,
            output_name,
            input_format: fmt(&in_cfg, in_sc.sample_format()),
            output_format: fmt(&out_cfg, out_sc.sample_format()),
        })
    }
}

fn build_input<T, P>(device: &Device, config: &StreamConfig, mut sink: InputSink<P>) -> Result<Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
    P: Processor,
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

fn build_output<T>(device: &Device, config: &StreamConfig, mut source: OutputSource) -> Result<Stream>
where
    T: SizedSample + FromSample<f32>,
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

/// Mic side: downmix to mono, cut into 10 ms blocks, hand them to the AI (if any), queue the results.
struct InputSink<P> {
    block: [f32; BLOCK_SIZE],
    fill: usize,
    seq: u64,
    processor: P,
    producer: Producer<f32>,
    stats: Arc<Stats>,
    ai: Option<AiLink>,
}

impl<P: Processor> InputSink<P> {
    fn new(processor: P, producer: Producer<f32>, stats: Arc<Stats>, ai: Option<AiLink>) -> Self {
        Self { block: [0.0; BLOCK_SIZE], fill: 0, seq: 0, processor, producer, stats, ai }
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
                self.run_block();
            }
        }
        self.stats.in_peak.fetch_max(peak);
    }

    fn run_block(&mut self) {
        let seq = self.seq;
        self.seq += 1;
        let Self { block, processor, producer, stats, ai, .. } = self;
        let stats: &Stats = stats;
        match ai {
            Some(link) => link.step(seq, block, stats, |b| emit(processor, producer, stats, b)),
            None => emit(processor, producer, stats, block),
        }
    }
}

/// Run the audio-thread processor on a released block and queue it for the output.
fn emit<P: Processor>(processor: &mut P, producer: &mut Producer<f32>, stats: &Stats, block: &[f32; BLOCK_SIZE]) {
    let mut block = *block;
    let t = Instant::now();
    processor.process(&mut block);
    stats.process_ns_max.fetch_max(t.elapsed().as_nanos() as u64, Relaxed);
    stats.blocks.fetch_add(1, Relaxed);

    // Whole blocks only, so a full ring drops a clean 10 ms instead of tearing one.
    match producer.write_chunk_uninit(BLOCK_SIZE) {
        Ok(chunk) => {
            chunk.fill_from_iter(block.iter().copied());
        }
        Err(_) => {
            stats.overruns.fetch_add(1, Relaxed);
        }
    }
}

/// Output side: keep about `target` samples queued and copy mono to every output channel.
struct OutputSource {
    consumer: Consumer<f32>,
    stats: Arc<Stats>,
    target: usize,
    /// Above this the input clock has run ahead of the output clock: trim back to `target`.
    max_fill: usize,
    /// Playing silence until `target` samples are queued (at start and after running dry).
    priming: bool,
}

impl OutputSource {
    fn new(consumer: Consumer<f32>, stats: Arc<Stats>, target: usize) -> Self {
        Self { consumer, stats, target, max_fill: target + 3 * BLOCK_SIZE, priming: true }
    }

    fn render<T: Sample + FromSample<f32>>(&mut self, data: &mut [T], channels: usize) {
        let frames = data.len() / channels;
        let mut avail = self.consumer.slots();

        if avail > self.max_fill + frames {
            // Step 1 drift handling: drop the excess (a tiny skip). Later: resample instead.
            let excess = avail - self.target - frames;
            if let Ok(chunk) = self.consumer.read_chunk(excess) {
                chunk.commit_all();
            }
            self.stats.drift_drops.fetch_add(excess as u64, Relaxed);
            avail -= excess;
        }
        self.stats.buffered.store(avail as u32, Relaxed);

        if self.priming && avail >= self.target {
            self.priming = false;
        }

        let mut peak = 0.0f32;
        let mut ran_dry = false;
        for frame in data.chunks_exact_mut(channels) {
            let s = if self.priming {
                0.0
            } else {
                match self.consumer.pop() {
                    Ok(s) => s,
                    Err(_) => {
                        ran_dry = true;
                        self.priming = true;
                        0.0
                    }
                }
            };
            peak = peak.max(s.abs());
            let v = T::from_sample(s);
            frame.fill(v);
        }
        if ran_dry {
            self.stats.underruns.fetch_add(1, Relaxed);
        }
        self.stats.out_peak.fetch_max(peak);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Gain(f32);
    impl Processor for Gain {
        fn process(&mut self, block: &mut [f32; BLOCK_SIZE]) {
            block.iter_mut().for_each(|s| *s *= self.0);
        }
    }

    fn pipe(target: usize) -> (InputSink<Gain>, OutputSource, Arc<Stats>) {
        let stats = Arc::new(Stats::default());
        let (p, c) = RingBuffer::<f32>::new(RING_CAPACITY);
        (InputSink::new(Gain(2.0), p, stats.clone(), None), OutputSource::new(c, stats.clone(), target), stats)
    }

    #[test]
    fn downmixes_blocks_and_processes() {
        let (mut sink, mut source, stats) = pipe(BLOCK_SIZE);
        // Stereo 0.1 / 0.3 -> mono 0.2 -> gain 2 -> 0.4. Feed 1.5 blocks: only one is released.
        let input: Vec<f32> = [0.1f32, 0.3].repeat(BLOCK_SIZE * 3 / 2);
        sink.write_interleaved(&input, 2);
        assert_eq!(stats.blocks.load(Relaxed), 1);
        assert_eq!(source.consumer.slots(), BLOCK_SIZE);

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
        let (mut sink, mut source, stats) = pipe(2 * BLOCK_SIZE);
        sink.write_interleaved(&vec![0.25f32; BLOCK_SIZE], 1);

        // One block queued, target is two: still priming, silence, no underrun.
        let mut out = vec![1.0f32; 100];
        source.render(&mut out, 1);
        assert!(out.iter().all(|&s| s == 0.0));
        assert_eq!(stats.underruns.load(Relaxed), 0);

        sink.write_interleaved(&vec![0.25f32; BLOCK_SIZE], 1);
        let mut out = vec![0.0f32; 3 * BLOCK_SIZE];
        source.render(&mut out, 1);
        assert!(out[..2 * BLOCK_SIZE].iter().all(|&s| (s - 0.5).abs() < 1e-6));
        assert!(out[2 * BLOCK_SIZE..].iter().all(|&s| s == 0.0));
        assert_eq!(stats.underruns.load(Relaxed), 1);
    }

    #[test]
    fn trims_buildup_from_clock_drift() {
        let (mut sink, mut source, stats) = pipe(BLOCK_SIZE);
        sink.write_interleaved(&vec![0.1f32; 10 * BLOCK_SIZE], 1);
        let mut out = vec![0.0f32; BLOCK_SIZE];
        source.render(&mut out, 1);
        assert!(stats.drift_drops.load(Relaxed) > 0);
        assert_eq!(source.consumer.slots(), BLOCK_SIZE, "trimmed back to target after playing");
    }

    #[test]
    fn full_ring_drops_whole_blocks() {
        let (mut sink, source, stats) = pipe(BLOCK_SIZE);
        let blocks_that_fit = RING_CAPACITY / BLOCK_SIZE;
        sink.write_interleaved(&vec![0.1f32; (blocks_that_fit + 2) * BLOCK_SIZE], 1);
        assert_eq!(stats.overruns.load(Relaxed), 2);
        assert_eq!(source.consumer.slots(), blocks_that_fit * BLOCK_SIZE);
    }
}
