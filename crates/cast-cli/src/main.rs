mod bench;
mod doctor;
mod devices_cmd;
mod profiles_cmd;
mod preview_cmd;
mod scan_cmd;
mod wav;

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use cast_engine::dsp::chain::CHAIN_LATENCY_MS;
use cast_engine::{
    find_virtual_output, list_devices, to_dbfs, ChainParams, Engine, EngineConfig, EngineKind, Intensity,
    MonitorConfig, StatsSnapshot, PRESET_NAMES,
};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "cast", version, about = "Cast mic enhancer: real mic -> engine -> virtual mic")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List audio inputs and outputs.
    List,
    /// Check the setup (VB-CABLE, 48 kHz, mic, model files, CPU) and print a fix for each problem.
    Doctor {
        /// Folder with the models (default: "models" next to cast.exe).
        #[arg(short, long)]
        models: Option<PathBuf>,
    },
    /// Developer view: mics with their Windows enhancements state and the apps using them; --watch for changes.
    Devices(devices_cmd::DevicesArgs),
    /// Per-app presets and per-mic profiles used by `cast run --auto`; no arguments lists them.
    Profiles(profiles_cmd::ProfilesArgs),
    /// Mic Scan A/B in a terminal: play a WAV raw, Enter flips to processed at the same spot.
    Preview(preview_cmd::PreviewArgs),
    /// List the built-in presets, or print one as JSON to start your own:
    /// `cast presets podcast > my.json`, then `cast run --preset my.json`.
    Presets {
        name: Option<String>,
    },
    /// Run the engine: mic -> Cast -> virtual cable, with live meters. Press Enter to stop.
    Run {
        /// Part of the mic's name (default: Windows default mic).
        #[arg(short, long)]
        input: Option<String>,
        /// Part of the output's name (default: the first virtual cable found, e.g. "CABLE Input").
        #[arg(short, long)]
        output: Option<String>,
        /// Noise removal: off, rnnoise (10 ms, lightest), dfn3-ll (10 ms, heavy on CPU), dpdfnet2 or
        /// dfn3 (default: best quality per CPU, 30 ms).
        #[arg(short, long, default_value = "dfn3")]
        engine: EngineKind,
        /// Built-in preset name or a JSON file. A file is reloaded whenever you save it.
        #[arg(short, long, default_value = "podcast")]
        preset: String,
        /// Override the preset's intensity: subtle, balanced or broadcast.
        #[arg(long)]
        intensity: Option<Intensity>,
        /// Folder with the DeepFilterNet models (default: "models" next to cast.exe).
        #[arg(short, long)]
        models: Option<PathBuf>,
        /// Audio queued before the output, in ms. The AI must finish each block within it.
        /// Lower = less delay, but more blocks go out raw (and below ~10 ms, dropouts).
        #[arg(short, long, default_value_t = 20)]
        buffer_ms: u32,
        /// Stop after this many seconds instead of waiting for Enter.
        #[arg(short, long)]
        seconds: Option<u64>,
        /// Switch presets by app and mic from `cast profiles` (app rule, then mic profile, then fallback).
        #[arg(long)]
        auto: bool,
        /// Also play the processed voice on this output (part of its name, e.g. your headphones).
        #[arg(long)]
        monitor: Option<String>,
        /// Monitor level relative to what goes out, in dB.
        #[arg(long, default_value_t = -6.0, allow_negative_numbers = true)]
        monitor_db: f32,
    },
    /// Mic Scan: ~8 s of quiet, then read a short text; grades your setup and saves a tuned preset.
    Scan {
        /// Part of the mic's name (default: Windows default mic).
        #[arg(short, long)]
        input: Option<String>,
        /// Analyze a WAV instead of recording: quiet first, then speech.
        #[arg(long)]
        file: Option<PathBuf>,
        /// With --file: seconds of quiet at the start.
        #[arg(long, default_value_t = 8.0)]
        silence_secs: f32,
        /// Preset to start from (intensity, AGC target, ...); the scan sets the rest.
        #[arg(short, long, default_value = "podcast")]
        preset: String,
        /// Where to save the tuned preset (default: my-mic.json next to cast.exe).
        #[arg(long)]
        save: Option<PathBuf>,
        /// Print the full report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Developer tool: record the raw mic to a 48 kHz WAV for `render`/`bench` (not part of the app).
    Capture {
        output: PathBuf,
        /// Part of the mic's name (default: Windows default mic).
        #[arg(short, long)]
        input: Option<String>,
        #[arg(short, long, default_value_t = 30.0)]
        seconds: f32,
    },
    /// Process a WAV file offline through the same pipeline as `run` (48 or 16 kHz in, 48 kHz out).
    Render {
        input: PathBuf,
        output: PathBuf,
        #[arg(short, long, default_value = "dfn3")]
        engine: EngineKind,
        /// Built-in preset name or a JSON file.
        #[arg(short, long, default_value = "podcast")]
        preset: String,
        #[arg(long)]
        intensity: Option<Intensity>,
        #[arg(short, long)]
        models: Option<PathBuf>,
    },
    /// Compare engines on a folder of WAV files: DNSMOS quality, SI-SDR (with --clean),
    /// measured delay, CPU and loudness.
    Bench {
        /// A noisy WAV file or a folder of them.
        noisy: PathBuf,
        /// Folder with the clean originals, same file names (enables SI-SDR).
        #[arg(long)]
        clean: Option<PathBuf>,
        /// Engines to compare, comma-separated.
        #[arg(short, long, value_delimiter = ',', default_value = "off,rnnoise,dfn3-ll,dfn3")]
        engines: Vec<EngineKind>,
        /// Chain preset around the AI. "off" (default) measures the AI alone.
        #[arg(short, long, default_value = "off")]
        preset: String,
        #[arg(short, long)]
        models: Option<PathBuf>,
        /// DNSMOS model (default: models/DNSMOS_sig_bak_ovr.onnx next to cast.exe).
        #[arg(long)]
        dnsmos: Option<PathBuf>,
        /// Only the first N files.
        #[arg(long)]
        limit: Option<usize>,
        /// Write per-file results to a CSV.
        #[arg(long)]
        csv: Option<PathBuf>,
        /// Loudness every clip is brought to before DNSMOS scores it, so level does not bias
        /// the comparison.
        #[arg(long, default_value_t = -26.0, allow_negative_numbers = true)]
        score_lufs: f32,
        /// Score clips at their own level instead.
        #[arg(long)]
        raw_level: bool,
    },
}

struct RunArgs {
    input: Option<String>,
    output: Option<String>,
    engine: EngineKind,
    preset: String,
    intensity: Option<Intensity>,
    models: Option<PathBuf>,
    buffer_ms: u32,
    seconds: Option<u64>,
    auto: bool,
    monitor: Option<MonitorConfig>,
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::List => list(),
        Command::Doctor { models } => doctor::run(models.unwrap_or_else(default_models_dir)),
        Command::Devices(args) => devices_cmd::run(args),
        Command::Profiles(args) => profiles_cmd::run(args),
        Command::Preview(args) => preview_cmd::run(args),
        Command::Presets { name } => presets(name),
        Command::Run { input, output, engine, preset, intensity, models, buffer_ms, seconds, auto, monitor, monitor_db } => {
            let monitor = monitor.map(|device| MonitorConfig { device, level_db: monitor_db });
            run(RunArgs { input, output, engine, preset, intensity, models, buffer_ms, seconds, auto, monitor })
        }
        Command::Scan { input, file, silence_secs, preset, save, json } => load_preset(&preset).and_then(|(base, _)| {
            let save = save.unwrap_or_else(|| default_models_dir().with_file_name("my-mic.json"));
            scan_cmd::run(scan_cmd::ScanArgs { input, file, silence_secs, base, save, json })
        }),
        Command::Capture { output, input, seconds } => capture(&output, input.as_deref(), seconds),
        Command::Render { input, output, engine, preset, intensity, models } => {
            load_preset(&preset).and_then(|(mut params, _)| {
                if let Some(i) = intensity {
                    params.intensity = i;
                }
                bench::render(&input, &output, engine, &params, &models.unwrap_or_else(default_models_dir))
            })
        }
        Command::Bench { noisy, clean, engines, preset, models, dnsmos, limit, csv, score_lufs, raw_level } => {
            load_preset(&preset).and_then(|(params, _)| {
                let models = models.unwrap_or_else(default_models_dir);
                let dnsmos = dnsmos.unwrap_or_else(|| models.join("DNSMOS_sig_bak_ovr.onnx"));
                let score_lufs = (!raw_level).then_some(score_lufs);
                bench::bench(bench::BenchArgs { noisy, clean, engines, params, models, dnsmos, limit, csv, score_lufs })
            })
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn list() -> cast_engine::Result<()> {
    let (inputs, outputs) = list_devices()?;
    for (title, devices) in [("Inputs", inputs), ("Outputs", outputs)] {
        println!("{title}:");
        for d in devices {
            let default = if d.is_default { " (default)" } else { "" };
            let rate = if d.supports_48k { "" } else { "  [no 48 kHz]" };
            println!("  {}{default}\n      {}{rate}", d.name, d.format);
        }
        println!();
    }
    match find_virtual_output() {
        Some(name) => println!("Cast will send to: {name}"),
        None => println!("No virtual cable found. Install VB-CABLE (`cast doctor` checks the setup), or pass --output."),
    }
    Ok(())
}

fn capture(output: &Path, input: Option<&str>, seconds: f32) -> cast_engine::Result<()> {
    println!("Recording {seconds:.0} s of raw mic audio. Talk as you normally would.");
    let (audio, name) = cast_engine::capture::capture(input, seconds, |done| {
        let left = (seconds - done).max(0.0);
        print!("\r  {:>4.1} s recorded, {:>4.1} s left   ", done, left);
        let _ = io::stdout().flush();
    })?;
    wav::write_48k(output, &audio)?;
    let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    println!("\nSaved {} ({name}, peak {:.1} dBFS)", output.display(), to_dbfs(peak));
    Ok(())
}

fn presets(name: Option<String>) -> cast_engine::Result<()> {
    match name {
        None => {
            println!("Built-in presets: {}", PRESET_NAMES.join(", "));
            println!("Print one as JSON with `cast presets <name>`.");
        }
        Some(n) => {
            let p = ChainParams::preset(&n).ok_or_else(|| format!("no preset \"{n}\" ({})", PRESET_NAMES.join(", ")))?;
            println!("{}", p.to_json());
        }
    }
    Ok(())
}

/// A built-in preset by name, or a JSON file.
fn load_preset(spec: &str) -> cast_engine::Result<(ChainParams, Option<PathBuf>)> {
    if let Some(p) = ChainParams::preset(spec) {
        return Ok((p, None));
    }
    let path = PathBuf::from(spec);
    if !path.is_file() {
        return Err(format!("\"{spec}\" is not a preset ({}) or a file", PRESET_NAMES.join(", ")).into());
    }
    let text = std::fs::read_to_string(&path)?;
    let params = ChainParams::from_json(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((params, Some(path)))
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// `models` next to the running exe.
fn default_models_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("models")))
        .unwrap_or_else(|| PathBuf::from("models"))
}

fn run(args: RunArgs) -> cast_engine::Result<()> {
    let output = match args.output {
        Some(o) => Some(o),
        None => Some(find_virtual_output().ok_or(
            "no virtual cable found. Install VB-CABLE, or pass --output \"<name>\" to test \
             (use headphones, not speakers, or you'll get feedback)",
        )?),
    };
    let (mut params, preset_file) = load_preset(&args.preset)?;
    if let Some(i) = args.intensity {
        params.intensity = i;
    }
    let config = EngineConfig {
        input: args.input,
        output,
        buffer_ms: args.buffer_ms,
        engine: args.engine,
        models: args.models.unwrap_or_else(default_models_dir),
    };

    let engine = Engine::start(&config, &params)?;
    println!("Cast running: engine {}, preset {}, intensity {}", config.engine, args.preset, params.intensity);
    println!("  mic:    {}  [{}]", engine.input_name, engine.input_format);
    println!("  output: {}  [{}]", engine.output_name, engine.output_format);
    if let Some(f) = &preset_file {
        println!("  editing {} applies it live", f.display());
    }
    if let Some(m) = args.monitor {
        let level = m.level_db;
        engine.set_monitor(Some(m))?;
        println!("  monitor: {}  [{level:+.0} dB]", engine.monitor_device().unwrap_or_default());
    }
    match args.seconds {
        Some(s) => println!("Running for {s} s. Type m + Enter to mute/unmute.\n"),
        None => println!("Press Enter to stop. Type m + Enter to mute/unmute.\n"),
    }

    let stop = Arc::new(AtomicBool::new(false));
    let mute_presses = Arc::new(AtomicU32::new(0));
    {
        let (stop, mute_presses) = (stop.clone(), mute_presses.clone());
        thread::spawn(move || {
            // "m" toggles mute; any other line stops. A closed stdin (scripts, services) must not.
            for line in io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                if line.trim().eq_ignore_ascii_case("m") {
                    mute_presses.fetch_add(1, Ordering::Relaxed);
                } else {
                    stop.store(true, Ordering::Relaxed);
                    break;
                }
            }
        });
    }

    let started = Instant::now();
    let deadline = args.seconds.map(Duration::from_secs);
    let mut preset_stamp = preset_file.as_deref().and_then(modified);
    let mut worst_latency = 0.0f32;
    let mut slowest_block_us = 0.0f32;
    let mut slowest_ai_us = 0.0f32;
    let mut lat = LatencyAverage::default();
    let mut chain = ChainTotals::default();
    let mut last = engine.stats.snapshot();
    let mut tick = 0u32;
    let mut auto = args.auto.then(|| profiles_cmd::Auto::new(&engine, config.input.as_deref(), args.intensity));
    while !stop.load(Ordering::Relaxed) && deadline.is_none_or(|d| started.elapsed() < d) {
        thread::sleep(Duration::from_millis(100));
        tick += 1;
        if mute_presses.swap(0, Ordering::Relaxed) % 2 == 1 {
            engine.set_muted(!engine.is_muted());
            println!("\n  {}", if engine.is_muted() { "MUTED (m + Enter to unmute)" } else { "unmuted" });
        }
        last = engine.stats.snapshot();
        // Skip the first half second while the queue fills, and AGC/loudness's first 3 s.
        if started.elapsed() > Duration::from_millis(500) {
            lat.add(&last);
            worst_latency = worst_latency.max(last.total_latency_ms());
        }
        if started.elapsed() > Duration::from_secs(3) {
            chain.add(&last);
        }
        slowest_block_us = slowest_block_us.max(last.process_us_max);
        slowest_ai_us = slowest_ai_us.max(last.ai_us_max);

        if let (Some(file), true) = (&preset_file, tick.is_multiple_of(5)) {
            let stamp = modified(file);
            if stamp != preset_stamp {
                preset_stamp = stamp;
                match load_preset(&file.to_string_lossy()) {
                    Ok((mut p, _)) => {
                        if let Some(i) = args.intensity {
                            p.intensity = i;
                        }
                        engine.set_params(&p);
                        println!("\rreloaded {}{:60}", file.display(), "");
                    }
                    Err(e) => println!("\rkept previous settings: {e}"),
                }
            }
        }
        if let Some(a) = &mut auto {
            a.tick(&engine);
        }

        print!("\r{}", meter_line(&last));
        let _ = io::stdout().flush();
    }

    drop(engine);
    println!("\n\nStopped after {:.0} s", started.elapsed().as_secs_f32());
    println!("  blocks out:        {}", last.blocks);
    println!("  dropouts:          {} underruns, {} overruns", last.underruns, last.overruns);
    println!("  drift trims:       {} samples", last.drift_drops);
    if config.engine != EngineKind::Off {
        let fell_back = if last.fallbacks > 0 { "  (fell back to rnnoise)" } else { "" };
        println!("  engine:            {}{fell_back}", last.engine);
        println!(
            "  AI time per block: {:.0} us average, {slowest_ai_us:.0} us worst (real-time factor {:.3})",
            last.ai_us_avg,
            last.ai_real_time_factor()
        );
        println!(
            "  AI late:           {} blocks sent raw, {} skipped, {} errors",
            last.ai_misses, last.ai_skipped, last.ai_errors
        );
    }
    if let Some(c) = chain.average() {
        println!(
            "  output loudness:   {:.1} LUFS short-term average (quietest {:.1}, loudest {:.1})",
            c.lufs, c.lufs_min, c.lufs_max
        );
        println!(
            "  chain, avg most reduction per 100 ms: expander {:.1}, plosive {:.1}, de-esser {:.1}, \
             compressor {:.1}, limiter {:.1} dB; AGC {:+.1} dB",
            c.expander, c.plosive, c.deesser, c.compressor, c.limiter, c.agc
        );
        println!("  breaths softened:  {} blocks", last.breaths);
    }
    if let Some(avg) = lat.average() {
        println!(
            "  latency:           {:.1} ms average, {worst_latency:.1} ms worst",
            avg.input + avg.queue + avg.model + CHAIN_LATENCY_MS + avg.output
        );
        println!(
            "    = mic device {:.1} + queue {:.1} + model {:.1} + chain {:.1} + output device {:.1} ms (averages)",
            avg.input, avg.queue, avg.model, CHAIN_LATENCY_MS, avg.output
        );
    }
    println!("  slowest block:     {slowest_block_us:.1} us on the audio thread");
    Ok(())
}

/// Running sums of each latency part, for the end-of-run breakdown.
#[derive(Default, Clone, Copy, Debug, PartialEq)]
struct LatencyAverage {
    input: f32,
    queue: f32,
    model: f32,
    output: f32,
    n: u32,
}

impl LatencyAverage {
    fn add(&mut self, s: &StatsSnapshot) {
        self.input += s.input_latency_ms;
        self.queue += s.buffered_ms;
        self.model += s.engine.algorithmic_latency_ms() + s.voices_latency_ms;
        self.output += s.output_latency_ms;
        self.n += 1;
    }

    fn average(&self) -> Option<LatencyAverage> {
        let n = self.n as f32;
        (self.n > 0).then(|| LatencyAverage {
            input: self.input / n,
            queue: self.queue / n,
            model: self.model / n,
            output: self.output / n,
            n: self.n,
        })
    }
}

/// Running sums of the chain meters, for the end-of-run summary.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ChainTotals {
    lufs: f32,
    lufs_min: f32,
    lufs_max: f32,
    expander: f32,
    plosive: f32,
    deesser: f32,
    compressor: f32,
    limiter: f32,
    agc: f32,
    n: u32,
}

impl Default for ChainTotals {
    fn default() -> Self {
        Self {
            lufs: 0.0,
            lufs_min: f32::MAX,
            lufs_max: f32::MIN,
            expander: 0.0,
            plosive: 0.0,
            deesser: 0.0,
            compressor: 0.0,
            limiter: 0.0,
            agc: 0.0,
            n: 0,
        }
    }
}

impl ChainTotals {
    fn add(&mut self, s: &StatsSnapshot) {
        self.lufs += s.lufs;
        self.lufs_min = self.lufs_min.min(s.lufs);
        self.lufs_max = self.lufs_max.max(s.lufs);
        self.expander += s.expander_gr;
        self.plosive += s.plosive_gr;
        self.deesser += s.deesser_gr;
        self.compressor += s.compressor_gr;
        self.limiter += s.limiter_gr;
        self.agc += s.agc_gain_db;
        self.n += 1;
    }

    fn average(&self) -> Option<ChainTotals> {
        let n = self.n as f32;
        (self.n > 0).then(|| ChainTotals {
            lufs: self.lufs / n,
            expander: self.expander / n,
            plosive: self.plosive / n,
            deesser: self.deesser / n,
            compressor: self.compressor / n,
            limiter: self.limiter / n,
            agc: self.agc / n,
            ..*self
        })
    }
}

fn meter_line(s: &StatsSnapshot) -> String {
    let engine = if s.fallbacks > 0 { format!("{}!", s.engine) } else { s.engine.to_string() };
    format!(
        "IN {} {:>6.1} | OUT {} {:>6.1} dBFS {:>6.1} LUFS | comp {:>4.1} lim {:>4.1} agc {:>+5.1} | {engine} {:>4.0}us | lat {:>5.1} ms | late {} drops {}/{}   ",
        bar(s.in_peak),
        to_dbfs(s.in_peak),
        bar(s.out_peak),
        to_dbfs(s.out_peak),
        s.lufs.max(-70.0),
        s.compressor_gr,
        s.limiter_gr,
        s.agc_gain_db,
        s.ai_us_max,
        s.total_latency_ms(),
        s.ai_misses,
        s.underruns,
        s.overruns,
    )
}

/// 12-cell bar from -60 dBFS to 0.
fn bar(peak: f32) -> String {
    const CELLS: usize = 12;
    let db = to_dbfs(peak).clamp(-60.0, 0.0);
    let lit = (((db + 60.0) / 60.0) * CELLS as f32).round() as usize;
    format!("{}{}", "#".repeat(lit), "-".repeat(CELLS - lit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_scales() {
        assert_eq!(bar(0.0), "-".repeat(12));
        assert_eq!(bar(1.0), "#".repeat(12));
        assert_eq!(bar(10f32.powf(-30.0 / 20.0)).matches('#').count(), 6);
    }

    #[test]
    fn run_flags_parse() {
        let cli = Cli::try_parse_from(["cast", "run", "--engine", "rnnoise", "--seconds", "5", "--intensity", "subtle"])
            .unwrap();
        let Command::Run { engine, seconds, intensity, preset, .. } = cli.command else { panic!() };
        assert_eq!(engine, EngineKind::RnNoise);
        assert_eq!(seconds, Some(5));
        assert_eq!(intensity, Some(Intensity::Subtle));
        assert_eq!(preset, "podcast");
        let cli = Cli::try_parse_from(["cast", "run"]).unwrap();
        let Command::Run { engine, .. } = cli.command else { panic!() };
        assert_eq!(engine, EngineKind::DeepFilter, "default engine");
        assert!(Cli::try_parse_from(["cast", "run", "--engine", "bogus"]).is_err());
        assert!(Cli::try_parse_from(["cast", "run", "--intensity", "loud"]).is_err());
        let cli = Cli::try_parse_from(["cast", "run", "--monitor", "Headphones", "--monitor-db", "-12"]).unwrap();
        let Command::Run { monitor, monitor_db, .. } = cli.command else { panic!() };
        assert_eq!((monitor.as_deref(), monitor_db), (Some("Headphones"), -12.0));
        let Command::Run { monitor, monitor_db, .. } = Cli::try_parse_from(["cast", "run"]).unwrap().command else {
            panic!()
        };
        assert_eq!((monitor, monitor_db), (None, -6.0), "monitor off by default, -6 dB when on");
    }

    #[test]
    fn doctor_flags_parse() {
        let cli = Cli::try_parse_from(["cast", "doctor"]).unwrap();
        assert!(matches!(cli.command, Command::Doctor { models: None }));
        let cli = Cli::try_parse_from(["cast", "doctor", "--models", "m"]).unwrap();
        let Command::Doctor { models } = cli.command else { panic!() };
        assert_eq!(models, Some(PathBuf::from("m")));
    }

    #[test]
    fn presets_load_by_name_or_file() {
        assert_eq!(load_preset("gaming").unwrap().0, ChainParams::preset("gaming").unwrap());
        assert!(load_preset("no-such-preset-or-file").is_err());

        let dir = std::env::temp_dir().join(format!("cast-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("mine.json");
        std::fs::write(&file, r#"{ "intensity": "subtle", "input_gain_db": 4 }"#).unwrap();
        let (p, path) = load_preset(&file.to_string_lossy()).unwrap();
        assert_eq!(p.intensity, Intensity::Subtle);
        assert_eq!(p.input_gain_db, 4.0);
        assert_eq!(path.as_deref(), Some(file.as_path()));
        std::fs::write(&file, "{ broken").unwrap();
        assert!(load_preset(&file.to_string_lossy()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
