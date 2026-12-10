//! Loads the fixed-size AP-BWE chunk model (60 STFT frames) with tract 0.21.4, checks it against
//! onnxruntime's output on the same input, and times one chunk on one thread.
//!
//! Usage: bwe-tract-probe <dir with apbwe_chunk60.onnx, in_*.bin, ref_*.bin>

use std::path::Path;
use std::time::Instant;

use tract_onnx::prelude::*;

const BINS: usize = 513;
const FRAMES: usize = 60;
/// New audio per chunk: 6 frames x 80 samples at 48 kHz = 10 ms.
const CHUNK_MS: f64 = 10.0;

fn read(dir: &Path, name: &str) -> TractResult<Tensor> {
    let bytes = std::fs::read(dir.join(name))?;
    let v: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    Ok(tract_ndarray::Array3::from_shape_vec((1, BINS, FRAMES), v)?.into_tensor())
}

fn main() -> TractResult<()> {
    let dir = std::env::args().nth(1).expect("usage: bwe-tract-probe <dir>");
    let dir = Path::new(&dir);
    let fact = || InferenceFact::dt_shape(f32::datum_type(), tvec!(1, BINS, FRAMES));

    let t = Instant::now();
    let model = match tract_onnx::onnx()
        .model_for_path(dir.join("apbwe_chunk60.onnx"))
        .and_then(|m| m.with_input_fact(0, fact()))
        .and_then(|m| m.with_input_fact(1, fact()))
        .and_then(|m| m.into_optimized())
        .and_then(|m| m.into_runnable())
    {
        Ok(m) => m,
        Err(e) => {
            println!("TRACT_LOAD=fail");
            println!("TRACT_ERROR={e:?}");
            return Ok(());
        }
    };
    println!("TRACT_LOAD=ok ({:.1} s)", t.elapsed().as_secs_f64());

    let (mag, pha) = (read(dir, "in_mag.bin")?, read(dir, "in_pha.bin")?);
    let (ref_mag, ref_pha) = (read(dir, "ref_mag.bin")?, read(dir, "ref_pha.bin")?);
    let out = model.run(tvec!(mag.clone().into(), pha.clone().into()))?;
    let err_mag = out[0]
        .as_slice::<f32>()?
        .iter()
        .zip(ref_mag.as_slice::<f32>()?)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    // Phase: compare on the circle.
    let err_pha = out[1]
        .as_slice::<f32>()?
        .iter()
        .zip(ref_pha.as_slice::<f32>()?)
        .map(|(a, b)| ((a - b).sin().atan2((a - b).cos())).abs())
        .fold(0f32, f32::max);
    println!("TRACT_VS_ORT_MAX_ERR mag={err_mag:.2e} pha={err_pha:.2e}");

    let reps = 30;
    let t = Instant::now();
    for _ in 0..reps {
        model.run(tvec!(mag.clone().into(), pha.clone().into()))?;
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / reps as f64;
    println!("TRACT_CHUNK60_MS={ms:.2}");
    println!("TRACT_CHUNK60_RTF={:.3}", ms / CHUNK_MS);
    // Lower bound for a stateful streaming port (no recomputed context): 6 of the 60 frames are new.
    println!("TRACT_PER_NEW_FRAME_RTF_LOWER_BOUND={:.3}", ms / CHUNK_MS * 6.0 / FRAMES as f64);
    Ok(())
}
