//! `cast preview <wav>`: Mic Scan's A/B toggle in a terminal. Plays the clip raw; Enter flips between raw
//! and processed at the same spot; `q` + Enter quits.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use cast_engine::preview::{ab_buffers, Player};
use cast_engine::EngineKind;

use crate::wav;

#[derive(clap::Args)]
pub struct PreviewArgs {
    /// Clip to compare (48 or 16 kHz WAV), e.g. a Mic Scan recording or `cast capture` output.
    wav: PathBuf,
    /// Built-in preset name or a preset JSON file (e.g. the one `cast scan` saved).
    #[arg(short, long, default_value = "podcast")]
    preset: String,
    /// Part of the output device's name (default: Windows default output). Use headphones.
    #[arg(short, long)]
    output: Option<String>,
    /// Noise removal engine for the processed side.
    #[arg(short, long, default_value = "dfn3")]
    engine: EngineKind,
    /// Folder with the DeepFilterNet models (default: "models" next to cast.exe).
    #[arg(short, long)]
    models: Option<PathBuf>,
    /// Play once instead of looping.
    #[arg(long)]
    once: bool,
}

pub fn run(args: PreviewArgs) -> cast_engine::Result<()> {
    let raw = wav::read_48k(&args.wav)?;
    let (params, _) = crate::load_preset(&args.preset)?;
    let models = args.models.unwrap_or_else(crate::default_models_dir);
    println!("Rendering {} with {} / {}...", args.wav.display(), args.engine, args.preset);
    let ab = ab_buffers(&raw, &params, args.engine, &models)?;
    println!(
        "  aligned by {:.1} ms; raw gain {:+.1} dB to match loudness",
        ab.delay_samples as f32 / 48.0,
        ab.raw_gain_db
    );

    let player = Player::play(ab.raw.clone(), args.output.as_deref())?;
    player.set_looping(!args.once);
    println!("Playing on {}. Enter = switch raw/processed, q + Enter = quit.\n", player.device_name);

    let (tx, keys) = mpsc::channel();
    thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let mut processed = false;
    loop {
        match keys.try_recv() {
            Ok(line) if line.trim().eq_ignore_ascii_case("q") => break,
            Ok(_) => {
                processed = !processed;
                player.switch(if processed { ab.processed.clone() } else { ab.raw.clone() });
            }
            Err(_) => {}
        }
        if player.finished() {
            break;
        }
        let side = if processed { "PROCESSED" } else { "RAW      " };
        print!("\r[{side}] {:5.1} / {:.1} s ", player.position_secs(), player.duration_secs());
        let _ = io::stdout().flush();
        thread::sleep(Duration::from_millis(50));
    }
    println!();
    Ok(())
}
