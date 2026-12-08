use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use cast_engine::{
    find_virtual_output, list_devices, to_dbfs, Engine, EngineConfig, EngineKind, Passthrough, StatsSnapshot,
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
    /// Run the engine: mic -> Cast -> virtual cable, with live meters. Press Enter to stop.
    Run {
        /// Part of the mic's name (default: Windows default mic).
        #[arg(short, long)]
        input: Option<String>,
        /// Part of the output's name (default: the first virtual cable found, e.g. "CABLE Input").
        #[arg(short, long)]
        output: Option<String>,
        /// Noise removal: off, rnnoise (~10 ms, lightest), dfn3-ll (~20 ms, heavy on CPU) or
        /// dfn3 (default: best quality, ~40 ms).
        #[arg(short, long, default_value = "dfn3")]
        engine: EngineKind,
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
    },
}

struct RunArgs {
    input: Option<String>,
    output: Option<String>,
    engine: EngineKind,
    models: Option<PathBuf>,
    buffer_ms: u32,
    seconds: Option<u64>,
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::List => list(),
        Command::Run { input, output, engine, models, buffer_ms, seconds } => {
            run(RunArgs { input, output, engine, models, buffer_ms, seconds })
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
        None => println!("No virtual cable found. Install VB-CABLE, or pass --output to pick an output."),
    }
    Ok(())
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
    let config = EngineConfig {
        input: args.input,
        output,
        buffer_ms: args.buffer_ms,
        engine: args.engine,
        models: args.models.unwrap_or_else(default_models_dir),
    };

    let engine = Engine::start(&config, Passthrough)?;
    println!("Cast running, engine {}", config.engine);
    println!("  mic:    {}  [{}]", engine.input_name, engine.input_format);
    println!("  output: {}  [{}]", engine.output_name, engine.output_format);
    match args.seconds {
        Some(s) => println!("Running for {s} s.\n"),
        None => println!("Press Enter to stop.\n"),
    }

    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        thread::spawn(move || {
            // Only a real line stops it; a closed stdin (scripts, services) must not.
            if let Some(Ok(_)) = io::stdin().lock().lines().next() {
                stop.store(true, Ordering::Relaxed);
            }
        });
    }

    let started = Instant::now();
    let deadline = args.seconds.map(Duration::from_secs);
    let mut worst_latency = 0.0f32;
    let mut slowest_block_us = 0.0f32;
    let mut slowest_ai_us = 0.0f32;
    let mut lat = LatencyAverage::default();
    let mut last = engine.stats.snapshot();
    while !stop.load(Ordering::Relaxed) && deadline.is_none_or(|d| started.elapsed() < d) {
        thread::sleep(Duration::from_millis(100));
        last = engine.stats.snapshot();
        // Skip the first half second while the queue fills.
        if started.elapsed() > Duration::from_millis(500) {
            lat.add(&last);
            worst_latency = worst_latency.max(last.total_latency_ms());
        }
        slowest_block_us = slowest_block_us.max(last.process_us_max);
        slowest_ai_us = slowest_ai_us.max(last.ai_us_max);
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
    if let Some(avg) = lat.average() {
        println!(
            "  latency:           {:.1} ms average, {worst_latency:.1} ms worst",
            avg.input + avg.queue + avg.model + avg.output
        );
        println!(
            "    = mic device {:.1} + queue {:.1} + model {:.1} + output device {:.1} ms (averages)",
            avg.input, avg.queue, avg.model, avg.output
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
        self.model += s.engine.algorithmic_latency_ms();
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

fn meter_line(s: &StatsSnapshot) -> String {
    let engine = if s.fallbacks > 0 { format!("{}!", s.engine) } else { s.engine.to_string() };
    format!(
        "IN {} {:>6.1} | OUT {} {:>6.1} dBFS | {engine} {:>5.0}us | lat {:>5.1} ms | late {} drops {}/{}   ",
        bar(s.in_peak),
        to_dbfs(s.in_peak),
        bar(s.out_peak),
        to_dbfs(s.out_peak),
        s.ai_us_max,
        s.total_latency_ms(),
        s.ai_misses,
        s.underruns,
        s.overruns,
    )
}

/// 20-cell bar from -60 dBFS to 0.
fn bar(peak: f32) -> String {
    const CELLS: usize = 20;
    let db = to_dbfs(peak).clamp(-60.0, 0.0);
    let lit = (((db + 60.0) / 60.0) * CELLS as f32).round() as usize;
    format!("{}{}", "#".repeat(lit), "-".repeat(CELLS - lit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_scales() {
        assert_eq!(bar(0.0), "-".repeat(20));
        assert_eq!(bar(1.0), "#".repeat(20));
        assert_eq!(bar(10f32.powf(-30.0 / 20.0)).matches('#').count(), 10);
    }

    #[test]
    fn engine_flag_parses() {
        let cli = Cli::try_parse_from(["cast", "run", "--engine", "rnnoise", "--seconds", "5"]).unwrap();
        let Command::Run { engine, seconds, .. } = cli.command else { panic!() };
        assert_eq!(engine, EngineKind::RnNoise);
        assert_eq!(seconds, Some(5));
        let cli = Cli::try_parse_from(["cast", "run"]).unwrap();
        let Command::Run { engine, .. } = cli.command else { panic!() };
        assert_eq!(engine, EngineKind::DeepFilter, "default engine");
        assert!(Cli::try_parse_from(["cast", "run", "--engine", "bogus"]).is_err());
    }
}
