//! `cast doctor`: checks the setup Cast needs (VB-CABLE, sample rates, a mic, model files, CPU)
//! and prints pass / warn / fail with a one-line fix for each.
//!
//! Gathering facts (devices, files, CPU) is kept apart from judging them, so the judging is
//! unit-tested without audio devices (CI has none).

use std::path::{Path, PathBuf};
use std::time::Duration;

use cast_engine::{list_devices, DeviceInfo, SAMPLE_RATE};

/// Where to change a device's rate, in words a user can follow.
const RATE_FIX: &str = "Win+R, mmsys.cpl, pick the device (Playback or Recording tab), Properties > Advanced > \
                        Default Format: 48000 Hz";

/// Model files next to cast.exe: (file, size in bytes from models/fetch.ps1, needed by, required).
const MODELS: &[(&str, u64, &str, bool)] = &[
    ("DeepFilterNet3_ll_onnx.tar.gz", 36_359_660, "the default engine (dfn3-ll)", true),
    ("DeepFilterNet3_onnx.tar.gz", 7_983_136, "--engine dfn3", false),
    ("hush_16k_onnx.tar.gz", 8_558_968, "\"Remove other voices\"", false),
    ("dpdfnet2_48khz_hr.onnx", 10_493_337, "--engine dpdfnet2", false),
    ("DNSMOS_sig_bak_ovr.onnx", 1_157_965, "the Mic Scan's AI listener", false),
];

/// Everything doctor looks at, gathered up front.
pub struct Facts {
    /// (inputs, outputs), or why they couldn't be listed.
    pub devices: Result<(Vec<DeviceInfo>, Vec<DeviceInfo>), String>,
    pub models_dir: PathBuf,
    /// Size of each file in [`MODELS`] (same order), `None` if missing.
    pub model_sizes: Vec<Option<u64>>,
    /// `None` if it couldn't be measured.
    pub cpu: Option<Cpu>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cpu {
    pub cores: usize,
    /// Share of all cores in use, 0..1.
    pub busy: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Clone)]
pub struct Check {
    /// Which area the check is about ("cable", "mic", ...); the tests group checks by it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub topic: &'static str,
    pub level: Level,
    pub what: String,
    pub fix: Option<String>,
}

impl Check {
    fn pass(topic: &'static str, what: String) -> Self {
        Self { topic, level: Level::Pass, what, fix: None }
    }
    fn warn(topic: &'static str, what: String, fix: impl Into<String>) -> Self {
        Self { topic, level: Level::Warn, what, fix: Some(fix.into()) }
    }
    fn fail(topic: &'static str, what: String, fix: impl Into<String>) -> Self {
        Self { topic, level: Level::Fail, what, fix: Some(fix.into()) }
    }
}

/// The playback end Cast writes into ("CABLE Input (VB-Audio Virtual Cable)").
fn is_cable_render(name: &str) -> bool {
    name.to_lowercase().contains("cable input")
}

/// The recording end apps pick as the mic ("CABLE Output (VB-Audio Virtual Cable)"), also after
/// the user renamed it, e.g. to "Cast Mic (VB-Audio Virtual Cable)".
fn is_cable_capture(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("cable output") || n.contains("vb-audio virtual cable") || n.contains("cast mic")
}

pub fn run(models_dir: PathBuf) -> cast_engine::Result<()> {
    println!("Cast doctor: checking your setup...\n");
    let checks = judge(&gather(models_dir));
    for c in &checks {
        let tag = match c.level {
            Level::Pass => "PASS",
            Level::Warn => "WARN",
            Level::Fail => "FAIL",
        };
        println!("  [{tag}] {}", c.what);
        if let Some(fix) = &c.fix {
            println!("         fix: {fix}");
        }
    }
    let fails = checks.iter().filter(|c| c.level == Level::Fail).count();
    let warns = checks.iter().filter(|c| c.level == Level::Warn).count();
    println!();
    match (fails, warns) {
        (0, 0) => println!("All good. In Discord/OBS, pick \"CABLE Output\" as the microphone."),
        (0, w) => println!("Ready, with {w} warning(s) above."),
        _ => {}
    }
    if fails > 0 {
        return Err(format!("{fails} check(s) failed; see the fixes above").into());
    }
    Ok(())
}

pub fn gather(models_dir: PathBuf) -> Facts {
    let devices = list_devices().map_err(|e| e.to_string());
    let model_sizes = MODELS.iter().map(|(file, ..)| file_size(&models_dir.join(file))).collect();
    let cpu = cpu_busy(Duration::from_millis(500)).map(|busy| Cpu {
        cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        busy,
    });
    Facts { devices, models_dir, model_sizes, cpu }
}

fn file_size(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| m.len())
}

pub fn judge(facts: &Facts) -> Vec<Check> {
    let mut checks = Vec::new();
    match &facts.devices {
        Ok((inputs, outputs)) => {
            judge_cable(inputs, outputs, &mut checks);
            judge_mic(inputs, &mut checks);
        }
        Err(e) => checks.push(Check::fail(
            "devices",
            format!("Couldn't list audio devices: {e}"),
            "Check that the Windows Audio service is running (services.msc), then try again",
        )),
    }
    judge_models(facts, &mut checks);
    if let Some(cpu) = facts.cpu {
        checks.push(judge_cpu(cpu));
    }
    checks
}

fn judge_cable(inputs: &[DeviceInfo], outputs: &[DeviceInfo], checks: &mut Vec<Check>) {
    let render = outputs.iter().find(|d| is_cable_render(&d.name));
    let capture = inputs.iter().find(|d| is_cable_capture(&d.name));
    let install = "Install VB-CABLE as administrator and reboot (docs/VBCABLE.md)";
    match (render, capture) {
        (Some(r), Some(c)) => checks.push(Check::pass(
            "cable",
            format!("VB-CABLE installed: Cast sends to \"{}\", apps use \"{}\" as the mic", r.name, c.name),
        )),
        (None, None) => checks.push(Check::fail("cable", "VB-CABLE not found".into(), install)),
        (Some(r), None) => checks.push(Check::fail(
            "cable",
            format!("VB-CABLE is only half there: found \"{}\" but no CABLE Output (recording device)", r.name),
            "Reinstall VB-CABLE as administrator and reboot (docs/VBCABLE.md)",
        )),
        (None, Some(c)) => checks.push(Check::fail(
            "cable",
            format!("VB-CABLE is only half there: found \"{}\" but no CABLE Input (playback device)", c.name),
            "Reinstall VB-CABLE as administrator and reboot (docs/VBCABLE.md)",
        )),
    }

    // Another rate works on either end (Cast or VB-CABLE converts), but costs a little quality.
    if let Some(r) = render {
        checks.push(match r.sample_rate {
            Some(SAMPLE_RATE) => Check::pass("cable-rate", format!("\"{}\" runs at 48 kHz", r.name)),
            Some(hz) => Check::warn(
                "cable-rate",
                format!("\"{}\" runs at {hz} Hz, so Cast converts its 48 kHz (small quality loss)", r.name),
                RATE_FIX,
            ),
            None => Check::warn("cable-rate", format!("Couldn't read the rate of \"{}\"", r.name), RATE_FIX),
        });
    }
    if let Some(c) = capture {
        checks.push(match c.sample_rate {
            Some(SAMPLE_RATE) => Check::pass("cable-rate", format!("\"{}\" runs at 48 kHz", c.name)),
            Some(hz) => Check::warn(
                "cable-rate",
                format!("\"{}\" runs at {hz} Hz, so VB-CABLE converts Cast's 48 kHz (small quality loss)", c.name),
                RATE_FIX,
            ),
            None => Check::warn("cable-rate", format!("Couldn't read the rate of \"{}\"", c.name), RATE_FIX),
        });
    }

    // Windows 10/11 may make a newly installed VB-CABLE the default devices.
    if let Some(d) = outputs.iter().find(|d| d.is_default && is_cable_render(&d.name)) {
        checks.push(Check::warn(
            "default-output",
            format!("Windows sends all PC sound to \"{}\", so you won't hear anything", d.name),
            "Set your speakers or headphones as the default output in Windows Sound settings",
        ));
    }
}

fn judge_mic(inputs: &[DeviceInfo], checks: &mut Vec<Check>) {
    let mics: Vec<&DeviceInfo> = inputs.iter().filter(|d| !is_cable_capture(&d.name)).collect();
    if mics.is_empty() {
        checks.push(Check::fail(
            "mic",
            "No microphone found".into(),
            "Plug in a mic, and allow desktop apps in Settings > Privacy & security > Microphone",
        ));
        return;
    }
    let default = inputs.iter().find(|d| d.is_default);
    let usable = mics.iter().find(|d| d.usable);
    let check = match (default, usable) {
        (Some(d), _) if !is_cable_capture(&d.name) && d.usable => {
            Check::pass("mic", format!("Microphone: \"{}\" (Windows default)", d.name))
        }
        (Some(d), Some(u)) if is_cable_capture(&d.name) => Check::warn(
            "mic",
            format!("Windows' default mic is \"{}\", the cable itself, not your real mic", d.name),
            format!(
                "Set your real mic as the default in Windows Sound settings, or run `cast run --input \"{}\"`",
                u.name
            ),
        ),
        (Some(d), Some(u)) => Check::warn(
            "mic",
            format!("Cast can't open the default mic \"{}\"", d.name),
            format!("Set another mic as the default, or run `cast run --input \"{}\"`", u.name),
        ),
        (None, Some(u)) => Check::warn(
            "mic",
            "No default mic is set in Windows".into(),
            format!("Set one in Windows Sound settings, or run `cast run --input \"{}\"`", u.name),
        ),
        (_, None) => {
            let names: Vec<&str> = mics.iter().map(|d| d.name.as_str()).collect();
            Check::fail("mic", format!("Cast can't open any microphone ({})", names.join(", ")), "Close other apps that use the mic, or plug it in again")
        }
    };
    checks.push(check);
}

fn judge_models(facts: &Facts, checks: &mut Vec<Check>) {
    let dir = facts.models_dir.display();
    for (&(file, expected, needed_by, required), size) in MODELS.iter().zip(&facts.model_sizes) {
        let problem = match *size {
            Some(s) if s == expected => {
                checks.push(Check::pass("model", format!("{file} present (for {needed_by})")));
                continue;
            }
            Some(s) => format!("{file} is {s} bytes, expected {expected} (damaged download?)"),
            None => format!("{file} missing from {dir} (needed for {needed_by})"),
        };
        let fix = "Run the Cast installer again, or unzip the whole download so models\\ sits next to cast.exe \
                   (from source: .\\models\\fetch.ps1)";
        checks.push(if required { Check::fail("model", problem, fix) } else { Check::warn("model", problem, fix) });
    }
}

fn judge_cpu(cpu: Cpu) -> Check {
    let busy = cpu.busy.clamp(0.0, 1.0);
    let free_cores = cpu.cores as f32 * (1.0 - busy);
    let what = format!("CPU {:.0}% busy across {} cores ({free_cores:.1} cores free)", busy * 100.0, cpu.cores);
    // dfn3-ll takes ~30% of one core on the dev PC; leave plenty of room for spikes and the game.
    if busy > 0.85 || free_cores < 0.5 {
        Check::warn("cpu", what, "Close heavy apps, or use `--engine rnnoise` (about 1% of one core)")
    } else {
        Check::pass("cpu", what)
    }
}

/// Share of all CPU time in use over `sample` (Windows `GetSystemTimes`), 0..1.
#[cfg(windows)]
fn cpu_busy(sample: Duration) -> Option<f32> {
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
    }
    /// (idle, total) in 100 ns units. Kernel time includes idle time.
    fn read() -> Option<(u64, u64)> {
        let (mut idle, mut kernel, mut user) = (FileTime::default(), FileTime::default(), FileTime::default());
        // SAFETY: three valid, writable FILETIME-layout structs.
        let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
        let t = |f: &FileTime| (u64::from(f.high) << 32) | u64::from(f.low);
        (ok != 0).then(|| (t(&idle), t(&kernel) + t(&user)))
    }
    let (idle0, total0) = read()?;
    std::thread::sleep(sample);
    let (idle1, total1) = read()?;
    let total = total1.checked_sub(total0).filter(|&t| t > 0)?;
    let idle = idle1.saturating_sub(idle0).min(total);
    Some(1.0 - idle as f32 / total as f32)
}

#[cfg(not(windows))]
fn cpu_busy(_sample: Duration) -> Option<f32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(name: &str, is_default: bool, rate: u32) -> DeviceInfo {
        DeviceInfo {
            name: name.into(),
            is_default,
            format: String::new(),
            usable: rate != 0,
            sample_rate: Some(rate),
        }
    }

    const CABLE_IN: &str = "CABLE Input (VB-Audio Virtual Cable)";
    const CABLE_OUT: &str = "CABLE Output (VB-Audio Virtual Cable)";
    const MIC: &str = "Microphone (Fantech MCX01)";

    fn good() -> Facts {
        Facts {
            devices: Ok((
                vec![dev(MIC, true, 48_000), dev(CABLE_OUT, false, 48_000)],
                vec![dev("Speakers (Realtek)", true, 48_000), dev(CABLE_IN, false, 48_000)],
            )),
            models_dir: PathBuf::from("models"),
            model_sizes: MODELS.iter().map(|m| Some(m.1)).collect(),
            cpu: Some(Cpu { cores: 8, busy: 0.2 }),
        }
    }

    fn levels(checks: &[Check], topic: &str) -> Vec<Level> {
        checks.iter().filter(|c| c.topic == topic).map(|c| c.level).collect()
    }

    fn worst(checks: &[Check]) -> Level {
        checks.iter().map(|c| c.level).max().unwrap()
    }

    #[test]
    fn healthy_setup_passes_everything() {
        let checks = judge(&good());
        assert_eq!(worst(&checks), Level::Pass, "{checks:#?}");
        assert_eq!(levels(&checks, "cable-rate"), [Level::Pass, Level::Pass]);
        assert_eq!(levels(&checks, "model").len(), MODELS.len());
        assert_eq!(levels(&checks, "cpu"), [Level::Pass]);
    }

    #[test]
    fn missing_or_half_cable_fails() {
        let mut f = good();
        f.devices = Ok((vec![dev(MIC, true, 48_000)], vec![dev("Speakers", true, 48_000)]));
        let checks = judge(&f);
        assert_eq!(levels(&checks, "cable"), [Level::Fail]);
        assert!(levels(&checks, "cable-rate").is_empty());

        f.devices = Ok((vec![dev(MIC, true, 48_000)], vec![dev(CABLE_IN, false, 48_000)]));
        let checks = judge(&f);
        let cable = checks.iter().find(|c| c.topic == "cable").unwrap();
        assert_eq!(cable.level, Level::Fail);
        assert!(cable.what.contains("no CABLE Output"), "{}", cable.what);
    }

    #[test]
    fn renamed_cable_output_still_counts() {
        let mut f = good();
        f.devices = Ok((
            vec![dev(MIC, true, 48_000), dev("Cast Mic (VB-Audio Virtual Cable)", false, 48_000)],
            vec![dev(CABLE_IN, false, 48_000)],
        ));
        assert_eq!(levels(&judge(&f), "cable"), [Level::Pass]);
    }

    #[test]
    fn cable_rates() {
        let mut f = good();
        f.devices = Ok((
            vec![dev(MIC, true, 48_000), dev(CABLE_OUT, false, 44_100)],
            vec![dev(CABLE_IN, false, 44_100)],
        ));
        let checks = judge(&f);
        // It works, but the conversions cost a little quality.
        assert_eq!(levels(&checks, "cable-rate"), [Level::Warn, Level::Warn]);
        assert!(checks.iter().any(|c| c.what.contains("44100 Hz")));

        let mut unknown = dev(CABLE_IN, false, 48_000);
        unknown.sample_rate = None;
        f.devices = Ok((vec![dev(MIC, true, 48_000), dev(CABLE_OUT, false, 48_000)], vec![unknown]));
        assert_eq!(levels(&judge(&f), "cable-rate"), [Level::Warn, Level::Pass]);
    }

    #[test]
    fn cable_as_default_output_warns() {
        let mut f = good();
        f.devices = Ok((
            vec![dev(MIC, true, 48_000), dev(CABLE_OUT, false, 48_000)],
            vec![dev("Speakers", false, 48_000), dev(CABLE_IN, true, 48_000)],
        ));
        assert_eq!(levels(&judge(&f), "default-output"), [Level::Warn]);
    }

    #[test]
    fn mic_cases() {
        let mut f = good();
        // The cable became the default mic: point at the real one.
        f.devices = Ok((
            vec![dev(MIC, false, 48_000), dev(CABLE_OUT, true, 48_000)],
            vec![dev(CABLE_IN, false, 48_000)],
        ));
        let checks = judge(&f);
        let mic = checks.iter().find(|c| c.topic == "mic").unwrap();
        assert_eq!(mic.level, Level::Warn);
        assert!(mic.fix.as_deref().unwrap().contains(MIC));

        // The default mic can't be opened, another one can.
        f.devices = Ok((
            vec![dev("Headset", true, 0), dev(MIC, false, 48_000), dev(CABLE_OUT, false, 48_000)],
            vec![dev(CABLE_IN, false, 48_000)],
        ));
        assert_eq!(levels(&judge(&f), "mic"), [Level::Warn]);

        // No default set.
        f.devices = Ok((vec![dev(MIC, false, 48_000)], vec![]));
        assert_eq!(levels(&judge(&f), "mic"), [Level::Warn]);

        // At another rate it is fine; one that can't be opened isn't.
        f.devices = Ok((vec![dev(MIC, true, 44_100)], vec![]));
        assert_eq!(levels(&judge(&f), "mic"), [Level::Pass]);
        f.devices = Ok((vec![dev(MIC, true, 0)], vec![]));
        assert_eq!(levels(&judge(&f), "mic"), [Level::Fail]);

        // Only the cable.
        f.devices = Ok((vec![dev(CABLE_OUT, true, 48_000)], vec![dev(CABLE_IN, false, 48_000)]));
        assert_eq!(levels(&judge(&f), "mic"), [Level::Fail]);
    }

    #[test]
    fn device_listing_error_fails() {
        let mut f = good();
        f.devices = Err("no audio service".into());
        let checks = judge(&f);
        assert_eq!(levels(&checks, "devices"), [Level::Fail]);
        assert!(levels(&checks, "cable").is_empty());
    }

    #[test]
    fn models_missing_or_wrong_size() {
        let mut f = good();
        f.model_sizes = vec![None; MODELS.len()];
        // The default engine's model is required; the others only warn.
        let mut expected = vec![Level::Warn; MODELS.len()];
        expected[0] = Level::Fail;
        assert_eq!(levels(&judge(&f), "model"), expected);
        f = good();
        f.model_sizes[0] = Some(123);
        let checks = judge(&f);
        let mut expected = vec![Level::Pass; MODELS.len()];
        expected[0] = Level::Fail;
        assert_eq!(levels(&checks, "model"), expected);
        assert!(checks.iter().any(|c| c.what.contains("123 bytes")));
    }

    #[test]
    fn model_sizes_match_fetch_script() {
        let script = include_str!("../../../models/fetch.ps1");
        for (file, size, ..) in MODELS {
            let line = script.lines().find(|l| l.contains(&format!("'{file}'"))).unwrap_or_else(|| panic!("{file}"));
            assert!(line.contains(&size.to_string()), "{file}: fetch.ps1 says {line}");
        }
    }

    #[test]
    fn cpu_headroom() {
        assert_eq!(judge_cpu(Cpu { cores: 8, busy: 0.3 }).level, Level::Pass);
        assert_eq!(judge_cpu(Cpu { cores: 8, busy: 0.95 }).level, Level::Warn);
        assert_eq!(judge_cpu(Cpu { cores: 2, busy: 0.8 }).level, Level::Warn, "0.4 cores free");
        let mut f = good();
        f.cpu = None;
        assert!(levels(&judge(&f), "cpu").is_empty());
    }
}
