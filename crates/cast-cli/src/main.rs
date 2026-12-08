use std::io::{self, BufRead, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use cast_engine::{find_virtual_output, list_devices, to_dbfs, Engine, EngineConfig, Passthrough, StatsSnapshot};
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
        /// Audio queued between mic and output, in ms. Lower = less delay, more risk of dropouts.
        #[arg(short, long, default_value_t = 20)]
        buffer_ms: u32,
        /// Stop after this many seconds instead of waiting for Enter.
        #[arg(short, long)]
        seconds: Option<u64>,
    },
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::List => list(),
        Command::Run { input, output, buffer_ms, seconds } => run(input, output, buffer_ms, seconds),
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

fn run(input: Option<String>, output: Option<String>, buffer_ms: u32, seconds: Option<u64>) -> cast_engine::Result<()> {
    let output = match output {
        Some(o) => Some(o),
        None => Some(find_virtual_output().ok_or(
            "no virtual cable found. Install VB-CABLE, or pass --output \"<name>\" to test \
             (use headphones, not speakers, or you'll get feedback)",
        )?),
    };

    let engine = Engine::start(&EngineConfig { input, output, buffer_ms }, Passthrough)?;
    println!("Cast running (passthrough)");
    println!("  mic:    {}  [{}]", engine.input_name, engine.input_format);
    println!("  output: {}  [{}]", engine.output_name, engine.output_format);
    match seconds {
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
    let deadline = seconds.map(Duration::from_secs);
    let mut worst_latency = 0.0f32;
    let mut slowest_block_us = 0.0f32;
    let mut last = engine.stats.snapshot();
    while !stop.load(Ordering::Relaxed) && deadline.map_or(true, |d| started.elapsed() < d) {
        thread::sleep(Duration::from_millis(100));
        last = engine.stats.snapshot();
        worst_latency = worst_latency.max(last.total_latency_ms());
        slowest_block_us = slowest_block_us.max(last.process_us_max);
        print!("\r{}", meter_line(&last));
        let _ = io::stdout().flush();
    }

    drop(engine);
    println!("\n\nStopped after {:.0} s", started.elapsed().as_secs_f32());
    println!("  blocks processed:  {}", last.blocks);
    println!("  dropouts:          {} underruns, {} overruns", last.underruns, last.overruns);
    println!("  drift trims:       {} samples", last.drift_drops);
    println!("  worst latency:     {worst_latency:.1} ms (input device + queue + output device)");
    println!("  slowest block:     {slowest_block_us:.1} us of a 10000 us budget");
    Ok(())
}

fn meter_line(s: &StatsSnapshot) -> String {
    format!(
        "IN {} {:>6.1} | OUT {} {:>6.1} dBFS | lat {:>5.1} ms | drops {}/{}   ",
        bar(s.in_peak),
        to_dbfs(s.in_peak),
        bar(s.out_peak),
        to_dbfs(s.out_peak),
        s.total_latency_ms(),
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
}
