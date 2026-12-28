//! `cast scan`: guided Mic Scan in the terminal, or on a WAV file.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use cast_engine::listen;
use cast_engine::scan::{self, Grade, NoiseKind, ScanReport, SCAN_SCRIPT, SILENCE_SECS, SPEECH_SECS};
use cast_engine::ChainParams;

use crate::wav;

pub struct ScanArgs {
    pub input: Option<String>,
    pub file: Option<PathBuf>,
    pub silence_secs: f32,
    pub base: ChainParams,
    pub save: PathBuf,
    pub json: bool,
}

pub fn run(args: ScanArgs) -> cast_engine::Result<()> {
    let (silence, speech) = match &args.file {
        Some(f) => {
            let audio = wav::read_48k(f)?;
            let cut = ((args.silence_secs * 48_000.0) as usize).min(audio.len());
            if cut < 48_000 || audio.len() - cut < 5 * 48_000 {
                return Err("need at least 1 s of silence and 5 s of speech in the file (see --silence-secs)".into());
            }
            (audio[..cut].to_vec(), audio[cut..].to_vec())
        }
        None => record(args.input.as_deref())?,
    };

    let mut report = scan::analyze(&silence, &speech, &args.base);
    let models = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("models"))).unwrap_or_default();
    eprintln!("Listening to {} versions of your voice...", listen::VERSIONS);
    if let Err(e) = listen::tune(&mut report, &speech, &models, &|| true, &|_| ()) {
        eprintln!("(Not fine-tuned by ear: {e})");
    }
    let live = args.file.is_none();
    if live {
        // Only a live scan knows which device it heard; a WAV file could be from anywhere.
        scan::add_system_checks(&mut report, args.input.as_deref());
    }
    // Without speech there is nothing tuned to save, and the file may hold an earlier, good scan.
    // A failed save must not cost the user the report they just read aloud for.
    let saved = if report.speech_found { save_preset(&args.save, &report.params) } else { Ok(()) };
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_report(&report, &args.save, saved.is_ok());
    }
    if live && report.speech_found {
        match scan::save_mic_profile(&report.params, args.input.as_deref()) {
            Ok(name) => eprintln!("Also saved as the profile for \"{name}\" (used by `cast run --auto`)."),
            Err(e) => eprintln!("(Not saved as a per-mic profile: {e})"),
        }
    }
    saved
}

fn save_preset(path: &Path, params: &ChainParams) -> cast_engine::Result<()> {
    std::fs::write(path, params.to_json())
        .map_err(|e| format!("couldn't save the preset to {}: {e} (pick another place with --save)", path.display()).into())
}

/// Guided capture: silence, then reading, in one continuous recording. Talks to the user on stderr,
/// so `cast scan --json > report.json` holds only the report.
fn record(input: Option<&str>) -> cast_engine::Result<(Vec<f32>, Vec<f32>)> {
    eprintln!("Mic Scan: {SILENCE_SECS:.0} s of quiet, then read a short text aloud for {SPEECH_SECS:.0} s.\n");
    eprintln!("Step 1: stay quiet (keep any usual background noise going).");
    let mut shown_script = false;
    let (audio, name) = cast_engine::capture::capture(input, SILENCE_SECS + SPEECH_SECS, |done| {
        if done < SILENCE_SECS {
            eprint!("\r  quiet... {:>2.0} s left   ", (SILENCE_SECS - done).ceil());
        } else {
            if !shown_script {
                shown_script = true;
                eprintln!("\r  quiet... done        \n");
                eprintln!("Step 2: read this aloud, at your normal distance and voice:\n");
                for line in wrap(SCAN_SCRIPT, 76) {
                    eprintln!("    {line}");
                }
                eprintln!();
            }
            eprint!("\r  reading... {:>2.0} s left   ", (SILENCE_SECS + SPEECH_SECS - done).ceil());
        }
        let _ = io::stderr().flush();
    })?;
    eprintln!("\r  done ({name}).            \n");
    let cut = (SILENCE_SECS * 48_000.0) as usize;
    Ok((audio[..cut].to_vec(), audio[cut..].to_vec()))
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let last = lines.last_mut().unwrap();
        if !last.is_empty() && last.len() + 1 + word.len() > width {
            lines.push(word.to_string());
        } else {
            if !last.is_empty() {
                last.push(' ');
            }
            last.push_str(word);
        }
    }
    lines
}

fn grade(g: Grade) -> &'static str {
    match g {
        Grade::A => "A",
        Grade::B => "B",
        Grade::C => "C",
        Grade::D => "D",
        Grade::F => "F",
    }
}

fn print_report(r: &ScanReport, path: &Path, saved: bool) {
    let Some(g) = &r.grades else {
        println!("No result: not enough speech.");
        println!("  background measured at {:.0} dBFS", r.noise_floor_dbfs);
        for t in &r.tips {
            println!("  {t}");
        }
        println!("\nYour preset was left unchanged ({}).", path.display());
        return;
    };
    println!("Overall: {}", grade(g.overall));
    println!(
        "  Noise {}   Room {}   Tone {}   Level {}   Mic {}\n",
        grade(g.noise),
        g.room.map_or("-", grade),
        g.tone.map_or("-", grade),
        grade(g.level),
        grade(g.mic)
    );
    let noise = match r.noise_kind {
        NoiseKind::Quiet => "quiet",
        NoiseKind::Steady => "steady (fan/AC-like)",
        NoiseKind::Bursty => "bursty (typing/clicks)",
    };
    println!("Measured:");
    println!("  background      {:.0} dBFS, {noise}; your voice is {:.0} dB above it", r.noise_floor_dbfs, r.snr_db);
    println!("  speech peaks    {:.1} dBFS{}", r.speech_peak_dbfs, if r.clipping { "  (clipping!)" } else { "" });
    println!("  mic             reaches ~{:.1} kHz: {}", r.bandwidth_hz / 1000.0, r.mic_guess);
    println!(
        "  hum / rumble    {} / {}",
        r.hum_hz.map_or("none".into(), |h| format!("{h:.0} Hz")),
        if r.rumble { "yes" } else { "none" }
    );
    println!(
        "  room            {}",
        r.reverb_s.map_or("not enough clear speech to tell".into(), |s| format!("~{s:.2} s reverb"))
    );
    match &r.tone {
        Some(t) => println!(
            "  tone shape      boom {:+.1}, mud {:+.1}, boxy {:+.1}, harsh {:+.1}, air {:+.1} dB",
            t.boom, t.mud, t.boxy, t.harsh, t.air
        ),
        None => println!("  tone            not judged (needs your voice 20 dB above a steady background)"),
    }
    println!("  plosives        {:.0} per minute\n", r.plosives_per_min);

    println!("What Cast did:");
    for a in &r.actions {
        println!("  - {a}");
    }
    if !r.tips.is_empty() {
        println!("\nTips:");
        for t in &r.tips {
            println!("  - {t}");
        }
    }
    if saved {
        println!("\nSaved your tuned preset to {}", path.display());
        println!("Use it:  cast run --preset \"{}\"", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_text() {
        let lines = wrap("one two three four five", 9);
        assert_eq!(lines, vec!["one two", "three", "four five"]);
        assert!(wrap(SCAN_SCRIPT, 76).iter().all(|l| l.len() <= 76));
    }

    #[test]
    fn scans_a_wav_file_and_saves_a_loadable_preset() {
        let dir = std::env::temp_dir().join(format!("cast-scan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut seed = 9u32;
        let mut audio: Vec<f32> = (0..48_000 * 4)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed as f32 / u32::MAX as f32 - 0.5) * 0.0006
            })
            .collect();
        audio.extend((0..48_000 * 8).map(|i| {
            let t = i as f32 / 48_000.0;
            let on = if (t * 3.0) as u32 % 4 == 3 { 0.0 } else { 1.0 };
            on * 0.05 * (1..30).map(|h| (2.0 * std::f32::consts::PI * 150.0 * h as f32 * t).sin() / h as f32).sum::<f32>()
        }));
        let clip = dir.join("clip.wav");
        wav::write_48k(&clip, &audio).unwrap();
        let save = dir.join("tuned.json");
        run(ScanArgs {
            input: None,
            file: Some(clip),
            silence_secs: 4.0,
            base: ChainParams::default(),
            save: save.clone(),
            json: false,
        })
        .unwrap();
        let p = ChainParams::from_json(&std::fs::read_to_string(&save).unwrap()).unwrap();
        assert!(p.input_gain_db > 0.0, "a quiet clip gets boosted");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn quiet_clip(dir: &Path) -> PathBuf {
        let mut seed = 3u32;
        let audio: Vec<f32> = (0..48_000 * 9)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed as f32 / u32::MAX as f32 - 0.5) * 0.002
            })
            .collect();
        let clip = dir.join("quiet.wav");
        wav::write_48k(&clip, &audio).unwrap();
        clip
    }

    #[test]
    fn a_scan_without_speech_keeps_the_preset_you_had() {
        let dir = std::env::temp_dir().join(format!("cast-scan-keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let save = dir.join("my-mic.json");
        std::fs::write(&save, "{ \"input_gain_db\": 12 }").unwrap();
        let args = |save: &Path| ScanArgs {
            input: None,
            file: Some(quiet_clip(&dir)),
            silence_secs: 4.0,
            base: ChainParams::default(),
            save: save.to_path_buf(),
            json: false,
        };
        run(args(&save)).unwrap();
        let after = std::fs::read_to_string(&save).unwrap();
        assert_eq!(after, "{ \"input_gain_db\": 12 }", "the tuned preset was overwritten");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_preset_that_cannot_be_saved_names_the_file() {
        let dir = std::env::temp_dir().join(format!("cast-scan-nosave-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let e = save_preset(&dir.join("missing").join("my-mic.json"), &ChainParams::default()).unwrap_err().to_string();
        assert!(e.contains("my-mic.json"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
