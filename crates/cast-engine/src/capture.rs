//! Developer tool: record the raw mic (48 kHz mono, nothing processed) for offline testing.
//! Not part of the app, which is live-only.

use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use rtrb::{Producer, RingBuffer};

use crate::convert::Recording;
use crate::devices::{find_device, pick_config};
use crate::{Result, SAMPLE_RATE};

/// Record `seconds` from the mic (`None` = Windows default). Calls `progress` with the seconds
/// captured so far about 10 times a second. Returns the audio and the device name.
pub fn capture(input: Option<&str>, seconds: f32, mut progress: impl FnMut(f32)) -> Result<(Vec<f32>, String)> {
    let done = capture_while(input, seconds, |t| {
        progress(t);
        true
    })?;
    done.ok_or_else(|| "recording cancelled".into())
}

/// As [`capture`], but stops and closes the mic as soon as `progress` returns false: `Ok(None)`.
pub fn capture_while(
    input: Option<&str>,
    seconds: f32,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Option<(Vec<f32>, String)>> {
    let mut stopped = false;
    let take = capture_until(input, seconds, |t| {
        stopped = !progress(t);
        !stopped
    })?;
    Ok((!stopped).then_some(take))
}

/// As [`capture_while`], but stopping early keeps what was recorded so far.
pub fn capture_until(
    input: Option<&str>,
    seconds: f32,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<(Vec<f32>, String)> {
    let host = cpal::default_host();
    let device = find_device(&host, input, true)?;
    let name = device.name()?;
    let sc = pick_config(&device, true)?;
    let config: StreamConfig = sc.config();
    let total = (seconds.max(0.1) * SAMPLE_RATE as f32) as usize;
    let (tx, mut rx) = RingBuffer::<f32>::new(total + SAMPLE_RATE as usize);

    let stream = match sc.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, &config, tx)?,
        SampleFormat::I16 => build::<i16>(&device, &config, tx)?,
        SampleFormat::I32 => build::<i32>(&device, &config, tx)?,
        f => return Err(format!("unsupported input format {f}").into()),
    };
    stream.play()?;

    let mut audio = Vec::with_capacity(total);
    let started = Instant::now();
    let give_up = Duration::from_secs_f32(seconds + 5.0);
    while audio.len() < total {
        while audio.len() < total {
            match rx.pop() {
                Ok(s) => audio.push(s),
                Err(_) => break,
            }
        }
        if !progress(audio.len() as f32 / SAMPLE_RATE as f32) {
            break;
        }
        if started.elapsed() > give_up {
            return Err(format!("\"{name}\" stopped delivering audio after {:.1} s", audio.len() as f32 / 48_000.0).into());
        }
        thread::sleep(Duration::from_millis(100));
    }
    drop(stream);
    Ok((audio, name))
}

fn build<T>(device: &Device, config: &StreamConfig, mut tx: Producer<f32>) -> Result<Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let mut convert = Recording::new(config.sample_rate.0);
    let stream = device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            for frame in data.chunks_exact(channels) {
                let s = frame.iter().map(|&x| f32::from_sample(x)).sum::<f32>() / channels as f32;
                match &mut convert {
                    None => _ = tx.push(s),
                    Some(c) => c.push(s, |s| _ = tx.push(s)),
                }
            }
        },
        |e| eprintln!("\ninput stream error: {e}"),
        None,
    )?;
    Ok(stream)
}
