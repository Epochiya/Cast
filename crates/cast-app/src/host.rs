//! The engine lives on its own thread (its audio streams can't move between threads); the UI
//! talks to it through commands and gets meters back as `stats` events about 30 times a second.
//! Mic Scan runs on a separate thread and reports through `scan-progress` / `scan-done` events.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use cast_engine::scan::{self, ScanReport, SCAN_SCRIPT, SILENCE_SECS, SPEECH_SECS};
use cast_engine::{find_virtual_output, to_dbfs, ChainParams, Engine, EngineConfig, EngineKind, StatsSnapshot, PRESET_NAMES};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

pub(crate) enum Cmd {
    Start { config: EngineConfig, params: ChainParams, reply: Sender<Result<EngineInfo, String>> },
    Stop,
    Params(ChainParams),
    /// Mute or unmute the running engine (tray, hotkeys, push-to-talk; see tray.rs).
    Mute(bool),
    /// Start again with the last settings, or defaults if never started (tray / hotkey "Cast on").
    Resume,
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
            fell_back: s.fallbacks > 0,
            compressor_gr: finite(s.compressor_gr, 0.0),
            limiter_gr: finite(s.limiter_gr, 0.0),
            agc_db: finite(s.agc_gain_db, 0.0),
            dropouts: s.underruns + s.overruns,
            late_blocks: s.ai_misses,
            muted: false,
        }
    }
}

fn engine_thread(app: AppHandle, rx: Receiver<Cmd>) {
    let mut engine: Option<Engine> = None;
    // What the engine last started with, for Resume.
    let mut last: Option<(EngineConfig, ChainParams)> = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(33)) {
            Ok(Cmd::Start { config, params, reply }) => {
                let result = start_engine(&mut engine, &config, &params);
                if result.is_ok() {
                    last = Some((config, params));
                }
                let _ = reply.send(result);
                crate::tray::engine_changed(&app, engine.is_some());
            }
            Ok(Cmd::Resume) if engine.is_none() => {
                let result = last.clone().map_or_else(default_start, Ok).and_then(|(config, params)| {
                    start_engine(&mut engine, &config, &params)?;
                    last = Some((config, params));
                    Ok(())
                });
                if let Err(e) = result {
                    let _ = app.emit("engine-error", e);
                }
                crate::tray::engine_changed(&app, engine.is_some());
            }
            Ok(Cmd::Resume) => {}
            Ok(Cmd::Stop) => {
                engine = None;
                crate::tray::engine_changed(&app, false);
            }
            Ok(Cmd::Params(p)) => {
                if let Some((_, lp)) = &mut last {
                    *lp = p;
                }
                if let Some(e) = &engine {
                    e.set_params(&p);
                }
            }
            Ok(Cmd::Mute(m)) => {
                if let Some(e) = &engine {
                    e.set_muted(m);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if let Some(e) = &engine {
            let mut dto = StatsDto::from(&e.stats.snapshot());
            dto.muted = e.is_muted();
            let _ = app.emit("stats", dto);
        }
    }
}

fn start_engine(slot: &mut Option<Engine>, config: &EngineConfig, params: &ChainParams) -> Result<EngineInfo, String> {
    *slot = None; // stop the old one before opening the devices again
    let e = Engine::start(config, params).map_err(|e| e.to_string())?;
    let info = EngineInfo {
        input: e.input_name.clone(),
        output: e.output_name.clone(),
        input_format: e.input_format.clone(),
        output_format: e.output_format.clone(),
    };
    *slot = Some(e);
    Ok(info)
}

/// Resume with nothing started yet: default mic, the virtual cable, dfn3, the first preset ("My mic" if
/// scanned, else Podcast).
fn default_start() -> Result<(EngineConfig, ChainParams), String> {
    let output = find_virtual_output().ok_or("No virtual cable found. Open Cast to choose an output.")?;
    let params = presets().into_iter().next().map(|p| p.params).unwrap_or_default();
    let config = EngineConfig {
        input: None,
        output: Some(output),
        buffer_ms: 20,
        engine: EngineKind::DeepFilter,
        models: models_dir(),
    };
    Ok((config, params))
}

/// `models` next to the running exe (same place as the CLI).
fn models_dir() -> PathBuf {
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
    supports_48k: bool,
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
        supports_48k: d.supports_48k,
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
) -> Result<EngineInfo, String> {
    let kind: EngineKind = engine.parse()?;
    let output = match output {
        Some(o) => Some(o),
        None => Some(find_virtual_output().ok_or(
            "No virtual cable found. Install VB-CABLE so apps can pick Cast as a mic, or choose an output \
             below to test with headphones.",
        )?),
    };
    let config = EngineConfig { input, output, buffer_ms: 20, engine: kind, models: models_dir() };
    crate::tray::params_changed(&app, &params);
    let (reply_tx, reply_rx) = mpsc::channel();
    host.send(Cmd::Start { config, params, reply: reply_tx })?;
    reply_rx.recv_timeout(Duration::from_secs(30)).map_err(|_| "the engine did not start in time".to_string())?
}

#[tauri::command]
pub fn stop(host: State<'_, Host>) -> Result<(), String> {
    host.send(Cmd::Stop)
}

#[tauri::command]
pub fn set_params(app: AppHandle, host: State<'_, Host>, params: ChainParams) -> Result<(), String> {
    crate::tray::params_changed(&app, &params);
    host.send(Cmd::Params(params))
}

#[derive(Serialize)]
pub struct PresetDto {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) params: ChainParams,
}

/// Built-in presets, plus "My mic" if a scan has been saved.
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
    for name in PRESET_NAMES {
        if let Some(params) = ChainParams::preset(name) {
            let mut label = name.to_string();
            label[..1].make_ascii_uppercase();
            out.push(PresetDto { id: name.into(), label, params });
        }
    }
    out
}

#[tauri::command]
pub fn save_my_mic(params: ChainParams) -> Result<(), String> {
    let path = my_mic_path()?;
    std::fs::write(&path, params.to_json()).map_err(|e| format!("{}: {e}", path.display()))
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
}

#[derive(Serialize, Clone)]
struct ScanDone {
    report: Option<ScanReport>,
    error: Option<String>,
}

/// Start a Mic Scan in the background; progress and the result arrive as events.
#[tauri::command]
pub fn scan(app: AppHandle, input: Option<String>, base: ChainParams) {
    thread::spawn(move || {
        let total = SILENCE_SECS + SPEECH_SECS;
        let result = cast_engine::capture::capture(input.as_deref(), total, |done| {
            let progress = if done < SILENCE_SECS {
                ScanProgress::Quiet { left: SILENCE_SECS - done }
            } else {
                ScanProgress::Reading { left: (total - done).max(0.0) }
            };
            let _ = app.emit("scan-progress", progress);
        });
        let _ = app.emit("scan-progress", ScanProgress::Analyzing);
        let done = match result {
            Ok((audio, _)) => {
                let cut = ((SILENCE_SECS * 48_000.0) as usize).min(audio.len());
                let report = scan::analyze(&audio[..cut], &audio[cut..], &base);
                ScanDone { report: Some(report), error: None }
            }
            Err(e) => ScanDone { report: None, error: Some(e.to_string()) },
        };
        let _ = app.emit("scan-done", done);
    });
}
