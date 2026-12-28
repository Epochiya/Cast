//! The engine lives on its own thread (its audio streams can't move between threads); the UI
//! talks to it through commands and gets meters back as `stats` events about 30 times a second.
//! Mic Scan runs on a separate thread and reports through `scan-progress` / `scan-done` events.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use cast_engine::listen;
use cast_engine::scan::{self, ScanReport, SCAN_SCRIPT, SILENCE_SECS, SPEECH_SECS};
use cast_engine::{
    find_virtual_output, to_dbfs, ChainParams, Engine, EngineConfig, EngineKind, MonitorConfig, StatsSnapshot, PRESET_NAMES,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

pub(crate) enum Cmd {
    Start { config: EngineConfig, params: ChainParams, reply: Sender<Result<EngineInfo, String>> },
    Stop,
    Params(ChainParams),
    /// Mute or unmute the running engine (tray, hotkeys, push-to-talk: tray.rs).
    Mute(bool),
    /// Open the mic again, or another one, without stopping the engine (recover.rs).
    ReopenInput { input: String, reply: Sender<bool> },
    /// Send the raw mic instead of the processed voice (tray.rs).
    Bypass(bool),
    /// Headphone monitor: (device name part, level dB) or None to turn it off.
    Monitor(Option<(String, f32)>, Sender<Result<(), String>>),
}

/// Shared with every command through Tauri's state.
pub struct Host {
    tx: Mutex<Option<Sender<Cmd>>>,
}

impl Default for Host {
    fn default() -> Self {
        Self::new()
    }
}

impl Host {
    pub fn new() -> Self {
        Self { tx: Mutex::new(None) }
    }

    /// Start the engine thread. Called once the app handle exists.
    pub fn attach(&self, app: AppHandle) {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("cast-engine-host".into())
            .spawn(move || engine_thread(app, rx))
            .expect("spawn engine host thread");
        if let Ok(mut slot) = self.tx.lock() {
            *slot = Some(tx);
        }
    }

    pub(crate) fn send(&self, cmd: Cmd) -> Result<(), String> {
        let slot = self.tx.lock().map_err(|_| "engine host lock poisoned".to_string())?;
        let tx = slot.as_ref().ok_or("engine host not running")?;
        tx.send(cmd).map_err(|_| "engine host stopped".to_string())
    }
}

#[derive(Serialize, Clone)]
pub struct EngineInfo {
    input: String,
    output: String,
    input_format: String,
    output_format: String,
}

/// What the UI draws, every ~33 ms while running.
#[derive(Serialize, Clone)]
struct StatsDto {
    in_db: f32,
    out_db: f32,
    lufs: f32,
    latency_ms: f32,
    ai_cpu_pct: f32,
    engine: String,
    fell_back: bool,
    compressor_gr: f32,
    limiter_gr: f32,
    agc_db: f32,
    dropouts: u64,
    late_blocks: u64,
    muted: bool,
    /// The raw mic goes out (`set_bypass`).
    bypassed: bool,
    /// Background noise of the mic and of Cast's output, dBFS, without the gain Cast adds; null until
    /// known. Noise removed: `1 - 10^((noise_out_db - noise_in_db) / 20)`.
    noise_in_db: Option<f32>,
    noise_out_db: Option<f32>,
    /// The AI is resting (nobody is talking).
    ai_idle: bool,
}

impl From<&StatsSnapshot> for StatsDto {
    fn from(s: &StatsSnapshot) -> Self {
        let finite = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        Self {
            in_db: to_dbfs(s.in_peak),
            out_db: to_dbfs(s.out_peak),
            lufs: finite(s.lufs, -70.0).max(-70.0),
            latency_ms: finite(s.total_latency_ms(), 0.0),
            ai_cpu_pct: finite(s.ai_real_time_factor() * 100.0, 0.0),
            engine: s.engine.name().to_string(),
            // Only while it lasts: the chosen model comes back by itself (see ai.rs).
            fell_back: s.fallbacks > 0 && s.engine == EngineKind::RnNoise,
            compressor_gr: finite(s.compressor_gr, 0.0),
            limiter_gr: finite(s.limiter_gr, 0.0),
            agc_db: finite(s.agc_gain_db, 0.0),
            dropouts: s.underruns + s.overruns,
            late_blocks: s.ai_misses,
            muted: s.muted,
            bypassed: s.bypassed,
            noise_in_db: s.noise_in_db,
            noise_out_db: s.noise_out_db,
            ai_idle: s.ai_idle,
        }
    }
}

fn engine_thread(app: AppHandle, rx: Receiver<Cmd>) {
    let mut engine: Option<Engine> = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(33)) {
            Ok(Cmd::Start { config, params, reply }) => {
                engine = None; // stop the old one before opening the devices again
                let started = crate::terms::check().and_then(|()| Engine::start(&config, &params).map_err(|e| e.to_string()));
                let result = started.map(|e| {
                    let info = EngineInfo {
                        input: e.input_name.clone(),
                        output: e.output_name.clone(),
                        input_format: e.input_format.clone(),
                        output_format: e.output_format.clone(),
                    };
                    engine = Some(e);
                    info
                });
                let _ = reply.send(result);
                crate::tray::engine_changed(&app, engine.as_ref());
            }
            Ok(Cmd::Stop) => {
                engine = None;
                crate::tray::engine_changed(&app, None);
            }
            Ok(Cmd::Mute(m)) => {
                if let Some(e) = &engine {
                    e.set_muted(m);
                }
            }
            Ok(Cmd::ReopenInput { input, reply }) => {
                let ok = engine.as_mut().is_some_and(|e| e.reopen_input(Some(&input)).is_ok());
                if ok {
                    crate::tray::input_reopened(&app, &input);
                }
                let _ = reply.send(ok);
            }
            Ok(Cmd::Bypass(on)) => {
                if let Some(e) = &engine {
                    e.set_bypass(on);
                }
            }
            Ok(Cmd::Params(p)) => {
                if let Some(e) = &engine {
                    e.set_params(&p);
                }
            }
            Ok(Cmd::Monitor(m, reply)) => {
                let result = match &engine {
                    None => Err("Turn Cast on first.".to_string()),
                    Some(e) => e
                        .set_monitor(m.map(|(device, level_db)| MonitorConfig { device, level_db }))
                        .map_err(|err| err.to_string()),
                };
                let _ = reply.send(result);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if let Some(e) = &engine {
            if e.take_input_error() {
                crate::recover::stream_failed(&app);
            }
            let _ = app.emit("stats", StatsDto::from(&e.stats.snapshot()));
        }
    }
}

/// `models` next to the running exe (same place as the CLI).
pub(crate) fn models_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("models")))
        .unwrap_or_else(|| PathBuf::from("models"))
}

/// `%APPDATA%\Cast`, where the scanned "My mic" preset lives.
fn data_dir() -> Result<PathBuf, String> {
    let base = std::env::var_os("APPDATA").ok_or("APPDATA is not set")?;
    let dir = PathBuf::from(base).join("Cast");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

fn my_mic_path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("my-mic.json"))
}

// ---------- commands ----------

#[derive(Serialize)]
pub struct DeviceDto {
    name: String,
    is_default: bool,
    format: String,
    usable: bool,
}

#[derive(Serialize)]
pub struct Devices {
    inputs: Vec<DeviceDto>,
    outputs: Vec<DeviceDto>,
    /// The virtual cable Cast writes into by default, if one is installed.
    virtual_output: Option<String>,
}

#[tauri::command]
pub fn list_devices() -> Result<Devices, String> {
    let (inputs, outputs) = cast_engine::list_devices().map_err(|e| e.to_string())?;
    let dto = |d: cast_engine::DeviceInfo| DeviceDto {
        name: d.name,
        is_default: d.is_default,
        format: d.format,
        usable: d.usable,
    };
    Ok(Devices {
        inputs: inputs.into_iter().map(dto).collect(),
        outputs: outputs.into_iter().map(dto).collect(),
        virtual_output: find_virtual_output(),
    })
}

#[tauri::command]
pub fn start(
    app: AppHandle,
    host: State<'_, Host>,
    input: Option<String>,
    output: Option<String>,
    engine: String,
    params: ChainParams,
    buffer: Option<u32>,
) -> Result<EngineInfo, String> {
    let kind: EngineKind = engine.parse()?;
    // Queue before the output (Settings > Latency). 20 ms measured safe on the dev PC; 10 ms gave a dropout.
    let buffer_ms = buffer.unwrap_or(20).clamp(10, 60);
    let output = match output {
        Some(o) => Some(o),
        None => Some(find_virtual_output().ok_or(
            "No virtual cable found. Install VB-CABLE so apps can pick Cast as a mic, or choose an output \
             below to test with headphones.",
        )?),
    };
    let config = EngineConfig { input, output, buffer_ms, engine: kind, models: models_dir() };
    crate::tray::starting(&app, &config, &params);
    let (reply_tx, reply_rx) = mpsc::channel();
    host.send(Cmd::Start { config, params, reply: reply_tx })?;
    reply_rx.recv_timeout(Duration::from_secs(30)).map_err(|_| "the engine did not start in time".to_string())?
}

#[tauri::command]
pub fn stop(app: AppHandle, host: State<'_, Host>) -> Result<(), String> {
    crate::tray::power_used(&app);
    host.send(Cmd::Stop)
}

#[tauri::command]
pub fn set_params(app: AppHandle, host: State<'_, Host>, params: ChainParams) -> Result<(), String> {
    crate::tray::params_changed(&app, &params);
    crate::auto::manual(&app);
    host.send(Cmd::Params(params))
}

/// Hear yourself processed on `device` (empty: whatever Windows plays through) at `level_db` relative to the output;
/// `device: None` turns the monitor off. Needs Cast to be on.
#[tauri::command]
pub fn set_monitor(host: State<'_, Host>, device: Option<String>, level_db: f32) -> Result<(), String> {
    let (reply_tx, reply_rx) = mpsc::channel();
    host.send(Cmd::Monitor(device.map(|d| (d, level_db)), reply_tx))?;
    reply_rx.recv_timeout(Duration::from_secs(10)).map_err(|_| "the monitor did not respond".to_string())?
}

#[derive(Serialize)]
pub struct PresetDto {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) params: ChainParams,
}

/// "My mic" if a scan has been saved, the user's own styles, then the built-in presets.
#[tauri::command]
pub fn presets() -> Vec<PresetDto> {
    let mut out = Vec::new();
    if let Some(params) = my_mic_path()
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| ChainParams::from_json(&t).ok())
    {
        out.push(PresetDto { id: "my-mic".into(), label: "My mic (scanned)".into(), params });
    }
    for (style, params) in crate::styles::presets() {
        out.push(PresetDto { id: style.id, label: style.name, params });
    }
    for name in PRESET_NAMES {
        if let Some(params) = ChainParams::preset(name) {
            let mut label = name.to_string();
            label[..1].make_ascii_uppercase();
            out.push(PresetDto { id: name.into(), label, params });
        }
    }
    out
}

/// Save scanned settings as "My mic", and as that mic's per-mic profile. Returns a note for the
/// UI when the profile part didn't work (the preset itself is still saved).
#[tauri::command]
pub fn save_my_mic(params: ChainParams, input: Option<String>) -> Result<Option<String>, String> {
    let path = my_mic_path()?;
    std::fs::write(&path, params.to_json()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(scan::save_mic_profile(&params, input.as_deref())
        .err()
        .map(|e| format!("Saved as My mic, but not as this mic's profile: {e}")))
}

#[derive(Serialize)]
pub struct ScanInfo {
    script: &'static str,
    silence_secs: f32,
    speech_secs: f32,
}

#[tauri::command]
pub fn scan_info() -> ScanInfo {
    ScanInfo { script: SCAN_SCRIPT, silence_secs: SILENCE_SECS, speech_secs: SPEECH_SECS }
}

#[derive(Serialize, Clone)]
#[serde(tag = "phase", rename_all = "lowercase")]
enum ScanProgress {
    Quiet { left: f32 },
    Reading { left: f32 },
    Analyzing,
    /// The AI listener has rated `done` of `of` versions.
    Listening { done: usize, of: usize },
}

#[derive(Serialize, Clone)]
struct ScanDone {
    report: Option<ScanReport>,
    error: Option<String>,
}

/// Which scan is the current one. Starting or cancelling a scan ends the one before it.
#[derive(Default)]
struct Turns(AtomicU64);

impl Turns {
    fn next(&self) -> u64 {
        self.0.fetch_add(1, Relaxed) + 1
    }
    fn is_current(&self, turn: u64) -> bool {
        self.0.load(Relaxed) == turn
    }
}

static SCANS: Turns = Turns(AtomicU64::new(0));

/// Stop a running Mic Scan and let go of the mic (within 0.1 s). No `scan-done` follows.
#[tauri::command]
pub fn scan_cancel() {
    SCANS.next();
}

/// Start a Mic Scan in the background; progress and the result arrive as events.
#[tauri::command]
pub fn scan(app: AppHandle, input: Option<String>, base: ChainParams) {
    let turn = SCANS.next();
    app.state::<crate::preview_host::Preview>().clear();
    thread::spawn(move || {
        if let Err(e) = crate::terms::check() {
            let _ = app.emit("scan-done", ScanDone { report: None, error: Some(e) });
            return;
        }
        let total = SILENCE_SECS + SPEECH_SECS;
        let result = cast_engine::capture::capture_while(input.as_deref(), total, |done| {
            if !SCANS.is_current(turn) {
                return false;
            }
            let progress = if done < SILENCE_SECS {
                ScanProgress::Quiet { left: SILENCE_SECS - done }
            } else {
                ScanProgress::Reading { left: (total - done).max(0.0) }
            };
            let _ = app.emit("scan-progress", progress);
            true
        });
        if !SCANS.is_current(turn) {
            return;
        }
        let done = match result {
            Ok(None) => return,
            Ok(Some((audio, _))) => {
                let _ = app.emit("scan-progress", ScanProgress::Analyzing);
                let cut = ((SILENCE_SECS * 48_000.0) as usize).min(audio.len());
                let mut report = scan::analyze(&audio[..cut], &audio[cut..], &base);
                scan::add_system_checks(&mut report, input.as_deref());
                // Fine-tuning is a bonus: without it the measured settings stand.
                let go = || SCANS.is_current(turn);
                let progress = |done| _ = app.emit("scan-progress", ScanProgress::Listening { done, of: listen::VERSIONS });
                if let Err(e) = listen::tune(&mut report, &audio[cut..], &models_dir(), &go, &progress) {
                    eprintln!("the listener couldn't fine-tune: {e}");
                }
                if !SCANS.is_current(turn) {
                    return; // cancelled while analyzing
                }
                // Keep the speech for the A/B preview on the Results screen.
                if report.speech_found {
                    app.state::<crate::preview_host::Preview>().set_clip(audio[cut..].to_vec());
                }
                ScanDone { report: Some(report), error: None }
            }
            Err(e) => ScanDone { report: None, error: Some(e.to_string()) },
        };
        let _ = app.emit("scan-done", done);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_or_starting_a_scan_ends_the_one_before() {
        let t = Turns::default();
        let first = t.next();
        assert!(t.is_current(first));
        t.next(); // cancelled
        assert!(!t.is_current(first));
        let second = t.next();
        assert!(t.is_current(second) && !t.is_current(first), "a new scan works right away");
    }
}
