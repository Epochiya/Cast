//! `cast render` and `cast bench`: the offline harness.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use cast_engine::dnsmos::{Dnsmos, DnsmosScore};
use cast_engine::metrics::{downsample_48k_to_16k, estimate_delay, integrated_lufs, si_sdr, true_peak_dbtp};
use cast_engine::offline::Renderer;
use cast_engine::{ChainParams, EngineKind};

use crate::wav;

/// Longest delay searched for when aligning output to input: 250 ms.
const MAX_DELAY: usize = 12_000;

pub fn render(
    input: &Path,
    output: &Path,
    engine: EngineKind,
    params: &ChainParams,
    models: &Path,
) -> cast_engine::Result<()> {
    let audio = wav::read_48k(input)?;
    let mut r = Renderer::new(engine, models, params)?;
    let out = r.process(&audio);
    wav::write_48k(output, &out)?;

    let lufs = |x: &[f32]| integrated_lufs(x).map_or("silent".to_string(), |l| format!("{l:.1} LUFS"));
    println!("{} -> {}", input.display(), output.display());
    println!("  length:     {:.1} s", audio.len() as f32 / 48_000.0);
    println!("  loudness:   {} in, {} out", lufs(&audio), lufs(&out));
    println!("  true peak:  {:.1} dBTP in, {:.1} dBTP out", true_peak_dbtp(&audio), true_peak_dbtp(&out));
    if engine != EngineKind::Off {
        println!("  AI ({engine}):  {:.1}% of one core", r.ai_real_time_factor() * 100.0);
        println!(
            "  smart idle: model skipped for {:.0}% of blocks, {:.2} model calls per block (idle {})",
            r.idle_share() * 100.0,
            r.model_calls_per_block(),
            if params.idle.enabled { "on" } else { "off" }
        );
    }
    println!("  chain:      {:.1}% of one core", r.chain_real_time_factor() * 100.0);
    Ok(())
}

pub struct BenchArgs {
    pub noisy: PathBuf,
    pub clean: Option<PathBuf>,
    pub engines: Vec<EngineKind>,
    pub params: ChainParams,
    pub models: PathBuf,
    pub dnsmos: PathBuf,
    pub limit: Option<usize>,
    pub csv: Option<PathBuf>,
    /// Loudness every clip is brought to before DNSMOS scores it (None = as is).
    pub score_lufs: Option<f32>,
}

/// 16 kHz audio for DNSMOS, first brought to `lufs` (gain only) when given. DNSMOS scores depend
/// on playback level, so without this a louder clip can score worse for being louder: the step 4
/// ablation showed +12 dB of plain gain alone costing 0.18 OVRL on the same audio.
fn for_scoring(audio: &[f32], lufs: Option<f32>) -> Vec<f32> {
    let gain = match (lufs, integrated_lufs(audio)) {
        (Some(target), Some(current)) => 10f32.powf((target - current) / 20.0),
        _ => 1.0,
    };
    let leveled: Vec<f32> = audio.iter().map(|s| s * gain).collect();
    downsample_48k_to_16k(&leveled)
}

/// WAV files in a folder (sorted), or the single file given.
fn wav_files(path: &Path) -> cast_engine::Result<Vec<PathBuf>> {
    if path.is_file() {
        return Ok(vec![path.to_path_buf()]);
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wav")))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(format!("no .wav files in {}", path.display()).into());
    }
    Ok(files)
}

#[derive(Default)]
struct Totals {
    n: usize,
    dnsmos: Vec<DnsmosScore>,
    si_sdr: Vec<f32>,
    delay_ms: Vec<f32>,
    lufs: Vec<f32>,
    ai_rtf: Vec<f64>,
    chain_rtf: Vec<f64>,
}

fn mean<T: Copy + Into<f64>>(v: &[T]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().map(|&x| x.into()).sum::<f64>() / v.len() as f64)
}

impl Totals {
    fn row(&self, label: &str) -> String {
        let d = |f: fn(&DnsmosScore) -> f32| {
            let v: Vec<f32> = self.dnsmos.iter().map(f).collect();
            mean(&v).map_or("    -".into(), |m| format!("{m:>5.2}"))
        };
        let opt = |v: Option<f64>, w: usize, p: usize| v.map_or(format!("{:>w$}", "-"), |m| format!("{m:>w$.p$}"));
        format!(
            "{label:<9} {:>5}  {} {} {}  {}  {}  {}  {}  {}",
            self.n,
            d(|s| s.ovrl),
            d(|s| s.sig),
            d(|s| s.bak),
            opt(mean(&self.si_sdr), 7, 1),
            opt(mean(&self.delay_ms), 8, 1),
            opt(mean(&self.ai_rtf).map(|r| r * 100.0), 6, 1),
            opt(mean(&self.chain_rtf).map(|r| r * 100.0), 6, 1),
            opt(mean(&self.lufs), 6, 1),
        )
    }
}

pub fn bench(args: BenchArgs) -> cast_engine::Result<()> {
    let mut files = wav_files(&args.noisy)?;
    if let Some(n) = args.limit {
        files.truncate(n);
    }
    let dnsmos = if args.dnsmos.is_file() {
        Some(Dnsmos::load(&args.dnsmos)?)
    } else {
        println!("(no DNSMOS model at {}: quality scores skipped)", args.dnsmos.display());
        None
    };
    let clean_for = |noisy: &Path| -> Option<PathBuf> {
        let dir = args.clean.as_ref()?;
        let p = dir.join(noisy.file_name()?);
        p.is_file().then_some(p)
    };

    if let Some(dir) = &args.clean {
        let found = files.iter().filter(|f| clean_for(f).is_some()).count();
        if found == 0 {
            return Err(format!("no file in {} has the same name as one of the noisy files", dir.display()).into());
        }
        if found < files.len() {
            println!("(SI-SDR covers {found} of {} files: the others have no clean original)", files.len());
        }
    }

    println!("{} files, preset intensity {}, engines: {}\n", files.len(), args.params.intensity, {
        let names: Vec<_> = args.engines.iter().map(|e| e.name()).collect();
        names.join(", ")
    });
    let header = format!(
        "{:<9} {:>5}  {:>5} {:>5} {:>5}  {:>7}  {:>8}  {:>6}  {:>6}  {:>6}",
        "engine", "files", "OVRL", "SIG", "BAK", "SI-SDR", "delay ms", "AI %", "chain%", "LUFS"
    );
    let mut csv = String::from("engine,file,ovrl,sig,bak,si_sdr_db,delay_ms,lufs\n");

    // The unprocessed input, as the baseline.
    let mut input_totals = Totals::default();
    let mut inputs = Vec::new();
    for f in &files {
        let audio = wav::read_48k(f)?;
        let clean = clean_for(f).map(|c| wav::read_48k(&c)).transpose()?;
        let score = dnsmos.as_ref().map(|m| m.score(&for_scoring(&audio, args.score_lufs))).transpose()?;
        let sdr = clean.as_ref().map(|c| si_sdr(c, &audio));
        record(&mut input_totals, &mut csv, "input", f, score, sdr, None, integrated_lufs(&audio));
        inputs.push((f.clone(), audio, clean));
    }

    let mut rows = vec![input_totals.row("input")];
    for &engine in &args.engines {
        let mut t = Totals::default();
        for (f, audio, clean) in &inputs {
            let mut r = Renderer::new(engine, &args.models, &args.params)?;
            let out = r.process(audio);
            let delay = estimate_delay(audio, &out, MAX_DELAY);
            let aligned = &out[delay..];
            let score = dnsmos.as_ref().map(|m| m.score(&for_scoring(aligned, args.score_lufs))).transpose()?;
            let sdr = clean.as_ref().map(|c| si_sdr(c, aligned));
            t.ai_rtf.push(r.ai_real_time_factor());
            t.chain_rtf.push(r.chain_real_time_factor());
            let delay_ms = delay as f32 / 48.0;
            record(&mut t, &mut csv, engine.name(), f, score, sdr, Some(delay_ms), integrated_lufs(aligned));
        }
        rows.push(t.row(engine.name()));
        print!("\r{} done", engine.name());
        let _ = std::io::Write::flush(&mut std::io::stdout());
    }

    println!("\r{header}");
    for r in rows {
        println!("{r}");
    }
    println!(
        "\nOVRL/SIG/BAK: DNSMOS P.835 (1-5, higher is better). SI-SDR: vs clean, dB (needs --clean).\n\
         delay: measured by cross-correlation. AI % / chain %: share of one CPU core."
    );
    match args.score_lufs {
        Some(l) => println!("DNSMOS scored with every clip leveled to {l:.0} LUFS (LUFS column is before leveling)."),
        None => println!("DNSMOS scored at each clip's own level (--raw-level): louder clips can score lower."),
    }
    if let Some(path) = &args.csv {
        std::fs::write(path, csv)?;
        println!("per-file results: {}", path.display());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn record(
    t: &mut Totals,
    csv: &mut String,
    label: &str,
    file: &Path,
    score: Option<DnsmosScore>,
    sdr: Option<f32>,
    delay_ms: Option<f32>,
    lufs: Option<f32>,
) {
    t.n += 1;
    if let Some(s) = score {
        t.dnsmos.push(s);
    }
    if let Some(v) = sdr {
        t.si_sdr.push(v);
    }
    if let Some(v) = delay_ms {
        t.delay_ms.push(v);
    }
    if let Some(v) = lufs {
        t.lufs.push(v);
    }
    let f = |v: Option<f32>| v.map_or(String::new(), |x| format!("{x:.3}"));
    let _ = writeln!(
        csv,
        "{label},{},{},{},{},{},{},{}",
        file.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
        f(score.map(|s| s.ovrl)),
        f(score.map(|s| s.sig)),
        f(score.map(|s| s.bak)),
        f(sdr),
        f(delay_ms),
        f(lufs),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bench_runs_end_to_end_on_synthetic_files() {
        let dir = std::env::temp_dir().join(format!("cast-bench-{}", std::process::id()));
        let (noisy, clean) = (dir.join("noisy"), dir.join("clean"));
        std::fs::create_dir_all(&noisy).unwrap();
        std::fs::create_dir_all(&clean).unwrap();
        // A "voice" (harmonics of 150 Hz, on/off) and the same with hiss.
        let mut seed = 5u32;
        let voice: Vec<f32> = (0..48_000 * 2)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                let on = if ((t * 2.0) as u32).is_multiple_of(2) { 1.0 } else { 0.0 };
                on * 0.2 * (1..5).map(|h| (2.0 * std::f32::consts::PI * 150.0 * h as f32 * t).sin() / h as f32).sum::<f32>()
            })
            .collect();
        let hissy: Vec<f32> = voice
            .iter()
            .map(|v| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                v + 0.02 * (seed as f32 / u32::MAX as f32 - 0.5)
            })
            .collect();
        wav::write_48k(&clean.join("a.wav"), &voice).unwrap();
        wav::write_48k(&noisy.join("a.wav"), &hissy).unwrap();

        let csv = dir.join("out.csv");
        bench(BenchArgs {
            noisy: noisy.clone(),
            clean: Some(clean),
            engines: vec![EngineKind::Off, EngineKind::RnNoise],
            params: ChainParams::preset("off").unwrap(),
            models: dir.clone(),
            dnsmos: dir.join("missing.onnx"),
            limit: None,
            csv: Some(csv.clone()),
            score_lufs: Some(-26.0),
        })
        .unwrap();
        let text = std::fs::read_to_string(&csv).unwrap();
        assert_eq!(text.lines().count(), 1 + 3, "header + input + 2 engines");
        // `off` with the `off` preset is only the limiter delay: 68 samples = 1.4 ms.
        let off = text.lines().find(|l| l.starts_with("off,")).unwrap();
        let delay: f32 = off.split(',').nth(6).unwrap().parse().unwrap();
        assert!((delay - 68.0 / 48.0).abs() < 0.05, "{off}");

        let out = dir.join("rendered.wav");
        render(&noisy.join("a.wav"), &out, EngineKind::RnNoise, &ChainParams::default(), &dir).unwrap();
        assert_eq!(wav::read_48k(&out).unwrap().len(), hissy.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_clean_folder_without_matching_files_is_an_error() {
        let dir = std::env::temp_dir().join(format!("cast-bench-clean-{}", std::process::id()));
        let (noisy, clean) = (dir.join("noisy"), dir.join("clean"));
        std::fs::create_dir_all(&noisy).unwrap();
        std::fs::create_dir_all(&clean).unwrap();
        wav::write_48k(&noisy.join("a.wav"), &[0.1; 48_000]).unwrap();
        wav::write_48k(&clean.join("b.wav"), &[0.1; 48_000]).unwrap();
        let r = bench(BenchArgs {
            noisy,
            clean: Some(clean),
            engines: vec![EngineKind::Off],
            params: ChainParams::preset("off").unwrap(),
            models: dir.clone(),
            dnsmos: dir.join("missing.onnx"),
            limit: None,
            csv: None,
            score_lufs: None,
        });
        assert!(r.is_err_and(|e| e.to_string().contains("same name")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
