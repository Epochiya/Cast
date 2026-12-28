//! Remembers how Cast was running, so it can carry on at the next launch: on or off, devices, engine,
//! buffer, settings and raw mic. Lives here rather than in the window, which is destroyed on close and
//! doesn't exist when Cast starts hidden with Windows.
//!
//! `%APPDATA%\Cast\session.json` is written about a second after a change and on quit, so it is also
//! right after a crash or a Windows shutdown.

use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use cast_engine::{ChainParams, EngineConfig, EngineKind};
use serde::{Deserialize, Serialize};
use tauri::{App, AppHandle, Emitter, Manager};

use crate::{app_settings, host, hotkeys, terms, tray};

/// At login the mic or the cable may show up late: keep trying for a minute.
const LAUNCH_TRIES: u32 = 12;
const LAUNCH_PAUSE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Session {
    on: bool,
    /// Part of the mic's name; null = Windows default.
    input: Option<String>,
    output: Option<String>,
    engine: String,
    /// 0: saved before 0.1.2, when "dfn3" was the default and not a choice.
    engine_choice: u8,
    buffer_ms: u32,
    params: ChainParams,
    bypassed: bool,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            on: false,
            input: None,
            output: None,
            engine: EngineKind::DEFAULT.name().into(),
            engine_choice: 0,
            buffer_ms: 20,
            params: ChainParams::default(),
            bypassed: false,
        }
    }
}

impl Session {
    fn new(on: bool, config: &EngineConfig, params: ChainParams, bypassed: bool) -> Self {
        Self {
            on,
            input: config.input.clone(),
            output: config.output.clone(),
            engine: config.engine.name().into(),
            engine_choice: 1,
            buffer_ms: config.buffer_ms,
            params,
            bypassed,
        }
    }

    fn config(&self, models: PathBuf) -> EngineConfig {
        EngineConfig {
            input: self.input.clone(),
            output: self.output.clone(),
            buffer_ms: self.buffer_ms.clamp(10, 60),
            engine: match self.engine.parse() {
                Ok(EngineKind::DeepFilter) if self.engine_choice == 0 => EngineKind::DEFAULT,
                other => other.unwrap_or(EngineKind::DEFAULT),
            },
            models,
        }
    }
}

pub struct SessionState {
    /// As last written.
    saved: Mutex<Option<Session>>,
    /// `tray::power_uses` at launch, while the last session is still being resumed: not running *yet* must
    /// not be saved as off.
    resuming: Mutex<Option<u64>>,
}

fn path() -> Option<PathBuf> {
    hotkeys::settings_path().map(|p| p.with_file_name("session.json"))
}

/// Takes over the last session and, if it was on, turns Cast on in the background. Call after
/// `tray::init`.
pub fn init(app: &mut App) {
    let last = path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str::<Session>(&t).ok());
    let app = app.handle().clone();
    let mut resuming = None;
    if let Some(s) = &last {
        // Also when it stays off: "Cast on" in the tray then means the same as last time.
        tray::restore(&app, &s.config(host::models_dir()), &s.params);
        tray::update(&app, |st| st.bypassed = s.bypassed);
        if s.on && app_settings::resume_on_launch(&app) && terms::accepted() {
            resuming = Some(tray::power_uses(&app));
        }
    }
    app.manage(SessionState { saved: Mutex::new(last.clone()), resuming: Mutex::new(resuming) });
    if let (Some(s), Some(uses)) = (last, resuming) {
        let app = app.clone();
        let _ = thread::Builder::new().name("cast-resume".into()).spawn(move || resume(&app, &s, uses));
    }
    let _ = thread::Builder::new().name("cast-session".into()).spawn(move || loop {
        thread::sleep(Duration::from_secs(1));
        save_now(&app);
    });
}

fn resume(app: &AppHandle, s: &Session, uses: u64) {
    let mut error = String::new();
    for attempt in 0..LAUNCH_TRIES {
        if attempt > 0 {
            thread::sleep(LAUNCH_PAUSE);
        }
        // Turned on or off by hand meanwhile: that wins.
        if tray::power_uses(app) != uses {
            return;
        }
        // The settings as they are now: a preset may have been picked while waiting.
        let params = tray::last_start(app).map_or(s.params, |(_, p)| p);
        match tray::start_and_wait(app, s.config(host::models_dir()), params) {
            Ok(()) => return,
            Err(e) => error = e,
        }
    }
    let _ = app.emit("engine-error", error);
}

/// Cast is turning itself on again after launch.
pub fn resuming(app: &AppHandle) -> bool {
    app.try_state::<SessionState>().is_some_and(|st| st.resuming.lock().unwrap_or_else(|e| e.into_inner()).is_some())
}

/// Writes the session if it changed. Never fails loudly: it's only a convenience.
pub fn save_now(app: &AppHandle) {
    let (Some(st), Some((config, params))) = (app.try_state::<SessionState>(), tray::last_start(app)) else { return };
    let (running, bypassed) = tray::running_state(app);
    let (params, bypassed) = crate::auto::home(app).unwrap_or((params, bypassed)); // an app's style is only for now
    let mut resuming = st.resuming.lock().unwrap_or_else(|e| e.into_inner());
    if running || resuming.is_some_and(|uses| uses != tray::power_uses(app)) {
        *resuming = None;
    }
    let now = Session::new(running || resuming.is_some(), &config, params, bypassed);
    let mut saved = st.saved.lock().unwrap_or_else(|e| e.into_inner());
    if saved.as_ref() == Some(&now) {
        return;
    }
    let (Some(path), Ok(text)) = (path(), serde_json::to_string_pretty(&now)) else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Write beside it, then swap: never half a file, even if Windows is shutting down.
    let temp = path.with_extension("tmp");
    if std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, &path)).is_ok() {
        *saved = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_comes_back_as_it_was() {
        let config = EngineConfig {
            input: Some("Fantech".into()),
            output: Some("CABLE Input".into()),
            buffer_ms: 30,
            engine: EngineKind::DeepFilterLl,
            models: PathBuf::from("models"),
        };
        let params = ChainParams::preset("gaming").unwrap();
        let s = Session::new(true, &config, params, true);
        let back: Session = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        let c = back.config(PathBuf::from("elsewhere"));
        assert_eq!((c.input, c.output, c.buffer_ms, c.engine), (config.input, config.output, 30, EngineKind::DeepFilterLl));
        assert_eq!(c.models, PathBuf::from("elsewhere"), "Cast may have been moved");
    }

    #[test]
    fn old_or_odd_files_are_harmless() {
        let old: Session = serde_json::from_str(r#"{"engine":"dfn3"}"#).unwrap();
        assert_eq!(old.config(PathBuf::new()).engine, EngineKind::DEFAULT, "the old default moves on");
        let chosen: Session = serde_json::from_str(r#"{"engine":"dfn3","engine_choice":1}"#).unwrap();
        assert_eq!(chosen.config(PathBuf::new()).engine, EngineKind::DeepFilter, "a choice stays");
        let s: Session = serde_json::from_str("{}").unwrap();
        assert!(!s.on, "never turns on by surprise");
        let s: Session = serde_json::from_str(r#"{"on":true,"engine":"gone","buffer_ms":100000,"new":1}"#).unwrap();
        let c = s.config(PathBuf::new());
        assert_eq!((c.engine, c.buffer_ms), (EngineKind::DEFAULT, 60));
    }
}
