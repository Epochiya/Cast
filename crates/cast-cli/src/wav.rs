//! WAV in/out for the offline tools. Cast works at 48 kHz mono; 16 kHz files are upsampled.

use std::path::Path;

use cast_engine::metrics::upsample_16k_to_48k;

/// Read any PCM/float WAV as mono `f32` (channels averaged), with its sample rate.
pub fn read_mono(path: &Path) -> cast_engine::Result<(Vec<f32>, u32)> {
    let mut reader = hound::WavReader::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let spec = reader.spec();
    let channels = spec.channels.max(1) as usize;
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            reader.samples::<i32>().map(|s| s.map(|v| v as f32 * scale)).collect::<Result<_, _>>()?
        }
    };
    let mono = interleaved.chunks(channels).map(|f| f.iter().sum::<f32>() / channels as f32).collect();
    Ok((mono, spec.sample_rate))
}

/// Read a WAV as 48 kHz mono.
pub fn read_48k(path: &Path) -> cast_engine::Result<Vec<f32>> {
    let (audio, rate) = read_mono(path)?;
    match rate {
        48_000 => Ok(audio),
        16_000 => Ok(upsample_16k_to_48k(&audio)),
        r => Err(format!("{}: {r} Hz is not supported (use 48000 or 16000 Hz)", path.display()).into()),
    }
}

/// Write 48 kHz mono 32-bit float.
pub fn write_48k(path: &Path, audio: &[f32]) -> cast_engine::Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 48_000,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(path, spec).map_err(|e| format!("{}: {e}", path.display()))?;
    for &s in audio {
        w.write_sample(s)?;
    }
    w.finalize()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_int_and_stereo_and_16k() {
        let dir = std::env::temp_dir().join(format!("cast-wav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let f = dir.join("float.wav");
        let audio: Vec<f32> = (0..480).map(|i| (i as f32 / 480.0) - 0.5).collect();
        write_48k(&f, &audio).unwrap();
        assert_eq!(read_48k(&f).unwrap(), audio);

        let i16_stereo = dir.join("int.wav");
        let spec = hound::WavSpec { channels: 2, sample_rate: 48_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&i16_stereo, spec).unwrap();
        for _ in 0..10 {
            w.write_sample(16384i16).unwrap(); // 0.5
            w.write_sample(0i16).unwrap();
        }
        w.finalize().unwrap();
        let mono = read_48k(&i16_stereo).unwrap();
        assert_eq!(mono.len(), 10);
        assert!(mono.iter().all(|&s| (s - 0.25).abs() < 1e-4));

        let low = dir.join("16k.wav");
        let spec = hound::WavSpec { channels: 1, sample_rate: 16_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&low, spec).unwrap();
        for _ in 0..160 {
            w.write_sample(0i16).unwrap();
        }
        w.finalize().unwrap();
        assert_eq!(read_48k(&low).unwrap().len(), 480);

        let odd = dir.join("44k.wav");
        let spec = hound::WavSpec { channels: 1, sample_rate: 44_100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        hound::WavWriter::create(&odd, spec).unwrap().finalize().unwrap();
        assert!(read_48k(&odd).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
