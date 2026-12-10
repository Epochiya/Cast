//! Automatic presets in the app (SPEC §6), like `cast run --auto`: an app rule when an app with a rule is
//! using Cast Mic, else the mic's own profile (saved by Mic Scan), else the fallback preset.
//!
//! Opt-in (`set_auto`, saved as `auto_presets` in `%APPDATA%\Cast\settings.json`). While the engine runs, a
//! background thread checks about once a second which apps are recording Cast Mic and which mic Cast
//! uses, and when the pick changes it sends the settings through the host and emits `auto-switch`.
//! It also emits `input-gone` / `input-back` when the mic Cast is using is unplugged / plugged back.
//!
//! Manual choice wins: picking a preset by hand (UI, tray, hotkey) or editing the chain pauses auto
//! until the set of apps using Cast Mic or the mic changes; then auto decides again.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use cast_engine::profiles::{self, AppUse, Decision, ProfileStore, Source};
use cast_engine::winaudio::{self, DeviceEvent, DeviceState, DeviceWatcher};
use cast_engine::ChainParams;
use serde::Serialize;
use tauri::{App, AppHandle, Emitter, Manager};

use crate::host::{self, Cmd, Host};
use crate::tray;

// ---------- the switching state machine (device-free, unit-tested) ----------

/// What auto reacts to: the mic Cast uses and which apps are using Cast Mic (names only; an app going
/// idle/active isn't a change of context).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Context {
    pub mic: Option<String>,
    pub apps: Vec<String>,
}

impl Context {
    pub fn new(mic: Option<String>, apps: &[AppUse]) -> Self {
        let mut names: Vec<String> = apps.iter().map(|a| a.exe.to_lowercase()).collect();
        names.sort();
        names.dedup();
        Self { mic, apps: names }
    }
}

#[derive(Debug, Default)]
pub struct Switcher {
    /// What auto last applied (`None` = nothing yet: apply whatever it decides next).
    applied: Option<Decision>,
    /// The context seen on the last tick.
    last: Option<Context>,
    /// Paused by a manual choice, in this context (`Some(None)` = paused before any tick).
    paused: Option<Option<Context>>,
}

impl Switcher {
    /// One check. Returns the decision to apply, if it changed (or auto just resumed).
    pub fn tick(&mut self, store: &ProfileStore, ctx: &Context, apps: &[AppUse]) -> Option<Decision> {
        if let Some(at) = &mut self.paused {
            match at {
                None => *at = Some(ctx.clone()),
                Some(p) if p == ctx => {}
                Some(_) => {
                    self.paused = None;
                    self.applied = None;
                }
            }
        }
        self.last = Some(ctx.clone());
        if self.paused.is_some() {
            return None;
        }
        let d = profiles::decide(store, ctx.mic.as_deref(), apps);
        if self.applied.as_ref() == Some(&d) {
            return None;
        }
        self.applied = Some(d.clone());
        Some(d)
    }

    /// The user picked settings by hand: pause until the context changes.
    pub fn manual(&mut self) {
        self.paused = Some(self.last.clone());
    }

    /// Engine (re)started or auto switched on: decide afresh.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn is_paused(&self) -> bool {
        self.paused.is_some()
    }
}

/// The capture end of the virtual cable Cast writes into; apps record from it.
/// "CABLE Input (VB-Audio Virtual Cable)" -> "CABLE Output (VB-Audio Virtual Cable)".
pub fn capture_side(output_name: &str) -> String {
    match output_name.find("Input") {
        Some(i) => format!("{}Output{}", &output_name[..i], &output_name[i + "Input".len()..]),
        None => output_name.to_string(),
    }
}

// ---------- runtime ----------

/// `auto-switch` event payload.
#[derive(Debug, Clone, Serialize)]
pub struct SwitchDto {
    /// "app", "mic" or "fallback".
    source: &'static str,
    /// What's running now, e.g. "Gaming" or "My mic: Microphone (Fantech Leviosa)".
    label: String,
    /// Why, e.g. "Discord.exe is using Cast Mic -> gaming".
    reason: String,
    /// Set when a rule's preset couldn't be loaded and a fallback was used.
    warning: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct InputDto {
    name: String,
}

pub struct AutoState {
    enabled: AtomicBool,
    switcher: Mutex<Switcher>,
    active: Mutex<Option<SwitchDto>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn init(app: &mut App) {
    app.manage(AutoState {
        enabled: AtomicBool::new(load_enabled()),
        switcher: Mutex::new(Switcher::default()),
        active: Mutex::new(None),
    });
    let handle = app.handle().clone();
    let _ = thread::Builder::new().name("cast-auto-presets".into()).spawn(move || run(handle));
}

/// Hook: settings were chosen by hand (UI `set_params`, tray or hotkey preset).
pub fn manual(app: &AppHandle) {
    if let Some(st) = app.try_state::<AutoState>() {
        if st.enabled.load(Relaxed) {
            lock(&st.switcher).manual();
        }
    }
}

/// Hook: the engine started or stopped.
pub fn engine_changed(app: &AppHandle) {
    if let Some(st) = app.try_state::<AutoState>() {
        lock(&st.switcher).reset();
        *lock(&st.active) = None;
    }
}

fn run(app: AppHandle) {
    let own_pid = std::process::id();
    // Resolved once per input name (the engine keeps one mic per run).
    let mut mic: Option<(String, Option<String>)> = None;
    let mut watcher: Option<DeviceWatcher> = None;
    let mut gone = false;
    loop {
        thread::sleep(Duration::from_secs(1));
        let Some(st) = app.try_state::<AutoState>() else { continue };
        let Some((input, output)) = tray::engine_devices(&app) else {
            mic = None;
            gone = false;
            continue;
        };

        if mic.as_ref().map(|(n, _)| n) != Some(&input) {
            let id = winaudio::find_capture(Some(&input)).map(|(id, _)| id);
            mic = Some((input.clone(), id));
            gone = false;
        }
        let mic_id = mic.as_ref().and_then(|(_, id)| id.clone());

        // Mic unplugged / back: reported whether or not auto presets are on.
        if watcher.is_none() {
            watcher = winaudio::watch_devices().ok();
        }
        if let Some(w) = &watcher {
            for e in w.events.try_iter() {
                let (id, state) = match e {
                    DeviceEvent::StateChanged { id, state, .. } => (id, state),
                    DeviceEvent::Removed { id, .. } => (id, DeviceState::NotPresent),
                    _ => continue,
                };
                if Some(&id) != mic_id.as_ref() {
                    continue;
                }
                let back = state == DeviceState::Active;
                if back == gone {
                    gone = !back;
                    let _ = app.emit(if back { "input-back" } else { "input-gone" }, InputDto { name: input.clone() });
                }
            }
        }

        if !st.enabled.load(Relaxed) {
            continue;
        }
        let store = ProfileStore::load(&profiles::default_path()).unwrap_or_default();
        let apps: Vec<AppUse> = winaudio::apps_using(&capture_side(&output))
            .into_iter()
            .filter(|a| a.pid != own_pid)
            .filter_map(|a| a.exe.map(|exe| AppUse { exe, active: a.active }))
            .collect();
        let ctx = Context::new(mic_id.clone(), &apps);
        let Some(decision) = lock(&st.switcher).tick(&store, &ctx, &apps) else { continue };
        let (params, warning) = profiles::resolve(&store, mic_id.as_deref(), &decision);
        apply(&app, &params);
        let dto = switch_dto(&decision, &params, warning);
        *lock(&st.active) = Some(dto.clone());
        let _ = app.emit("auto-switch", dto);
    }
}

/// Sends settings to the engine and lets the tray show the preset, without counting as a manual pick.
fn apply(app: &AppHandle, params: &ChainParams) {
    let _ = app.state::<Host>().send(Cmd::Params(*params));
    tray::params_changed(app, params);
}

fn switch_dto(d: &Decision, params: &ChainParams, warning: Option<String>) -> SwitchDto {
    let preset_label = host::presets().into_iter().find(|p| p.params == *params).map(|p| p.label);
    let (source, label) = match &d.source {
        Source::App { .. } => ("app", preset_label.unwrap_or_else(|| "Custom preset".into())),
        Source::Mic { name } => ("mic", format!("My mic: {name}")),
        Source::Fallback => ("fallback", preset_label.unwrap_or_else(|| "Custom preset".into())),
    };
    SwitchDto { source, label, reason: d.describe(), warning }
}

// ---------- settings ----------

const SETTINGS_KEY: &str = "auto_presets";

fn settings_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Cast").join("settings.json"))
}

fn load_enabled() -> bool {
    settings_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get(SETTINGS_KEY).and_then(|b| b.as_bool()))
        .unwrap_or(false)
}

/// Sets one key in settings.json, keeping everything else.
fn save_enabled(on: bool) -> Result<(), String> {
    let path = settings_path().ok_or("APPDATA is not set")?;
    let mut v = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .filter(|v| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}));
    v[SETTINGS_KEY] = serde_json::Value::Bool(on);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// A preset id from the `presets` command ("gaming", "my-mic") or a preset file -> a spec the profile
/// store keeps (built-in name or file path).
fn preset_spec(preset: &str) -> Result<String, String> {
    if preset == "my-mic" {
        let base = std::env::var_os("APPDATA").ok_or("APPDATA is not set")?;
        return Ok(PathBuf::from(base).join("Cast").join("my-mic.json").to_string_lossy().into_owned());
    }
    profiles::load_spec(preset).map_err(|e| e.to_string())?;
    Ok(match cast_engine::PRESET_NAMES.iter().find(|n| n.eq_ignore_ascii_case(preset)) {
        Some(n) => n.to_string(),
        None => preset.to_string(),
    })
}

// ---------- commands ----------

#[derive(Serialize)]
pub struct AppRuleDto {
    exe: String,
    preset: String,
}

#[derive(Serialize)]
pub struct MicProfileDto {
    id: String,
    name: String,
}

#[derive(Serialize)]
pub struct ProfilesDto {
    /// Auto presets on.
    auto: bool,
    /// Paused because the user picked settings by hand (until the app or mic changes).
    paused: bool,
    /// What auto last applied while running, if anything.
    active: Option<SwitchDto>,
    fallback: String,
    apps: Vec<AppRuleDto>,
    /// Mics with a saved profile (from Mic Scan).
    mics: Vec<MicProfileDto>,
}

#[tauri::command]
pub fn get_profiles(app: AppHandle) -> Result<ProfilesDto, String> {
    let store = ProfileStore::load(&profiles::default_path()).map_err(|e| e.to_string())?;
    let st = app.state::<AutoState>();
    let paused = lock(&st.switcher).is_paused();
    let active = lock(&st.active).clone();
    Ok(ProfilesDto {
        auto: st.enabled.load(Relaxed),
        paused,
        active,
        fallback: store.fallback.clone(),
        apps: store.apps.iter().map(|(exe, preset)| AppRuleDto { exe: exe.clone(), preset: preset.clone() }).collect(),
        mics: store.mics.iter().map(|(id, m)| MicProfileDto { id: id.clone(), name: m.name.clone() }).collect(),
    })
}

/// `preset`: a preset id as `presets` lists it ("gaming", "my-mic") or a preset JSON file path.
#[tauri::command]
pub fn set_app_rule(app: AppHandle, exe: String, preset: String) -> Result<ProfilesDto, String> {
    let exe = exe.trim().to_string();
    if exe.is_empty() {
        return Err("Enter the app's exe name, e.g. Discord.exe".into());
    }
    let spec = preset_spec(&preset)?;
    let path = profiles::default_path();
    let mut store = ProfileStore::load(&path).map_err(|e| e.to_string())?;
    store.set_app(&exe, &spec);
    store.save(&path).map_err(|e| e.to_string())?;
    get_profiles(app)
}

#[tauri::command]
pub fn remove_app_rule(app: AppHandle, exe: String) -> Result<ProfilesDto, String> {
    let path = profiles::default_path();
    let mut store = ProfileStore::load(&path).map_err(|e| e.to_string())?;
    if store.remove_app(&exe) {
        store.save(&path).map_err(|e| e.to_string())?;
    }
    get_profiles(app)
}

#[tauri::command]
pub fn set_auto(app: AppHandle, enabled: bool) -> Result<ProfilesDto, String> {
    save_enabled(enabled)?;
    let st = app.state::<AutoState>();
    st.enabled.store(enabled, Relaxed);
    lock(&st.switcher).reset();
    *lock(&st.active) = None;
    get_profiles(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIC: &str = "{0.0.1.00000000}.{11111111-1111-1111-1111-111111111111}";
    const OTHER_MIC: &str = "{0.0.1.00000000}.{22222222-2222-2222-2222-222222222222}";

    fn app(exe: &str, active: bool) -> AppUse {
        AppUse { exe: exe.into(), active }
    }

    fn store() -> ProfileStore {
        let mut s = ProfileStore::default();
        s.set_mic(MIC, "Microphone (Fantech Leviosa)", ChainParams { input_gain_db: 4.0, ..ChainParams::default() });
        s.set_app("Discord.exe", "gaming");
        s
    }

    fn tick(sw: &mut Switcher, s: &ProfileStore, mic: &str, apps: &[AppUse]) -> Option<Source> {
        let ctx = Context::new(Some(mic.to_string()), apps);
        sw.tick(s, &ctx, apps).map(|d| d.source)
    }

    #[test]
    fn applies_on_change_only() {
        let (mut sw, s) = (Switcher::default(), store());
        assert!(matches!(tick(&mut sw, &s, MIC, &[]), Some(Source::Mic { .. })));
        assert_eq!(tick(&mut sw, &s, MIC, &[]), None, "same pick: nothing to send");
        let discord = [app("Discord.exe", true)];
        assert_eq!(tick(&mut sw, &s, MIC, &discord), Some(Source::App { exe: "Discord.exe".into() }));
        assert_eq!(tick(&mut sw, &s, MIC, &discord), None);
        assert!(matches!(tick(&mut sw, &s, MIC, &[]), Some(Source::Mic { .. })), "Discord left: back to the mic");
    }

    #[test]
    fn manual_pick_pauses_until_the_apps_change() {
        let (mut sw, s) = (Switcher::default(), store());
        let discord = [app("Discord.exe", true)];
        assert!(tick(&mut sw, &s, MIC, &discord).is_some());
        sw.manual();
        assert!(sw.is_paused());
        assert_eq!(tick(&mut sw, &s, MIC, &discord), None, "paused: the hand-picked preset stays");
        // Discord going idle isn't a change of context.
        assert_eq!(tick(&mut sw, &s, MIC, &[app("Discord.exe", false)]), None);
        // OBS joins: context changed, auto decides again (and re-applies even the same pick).
        let both = [app("Discord.exe", true), app("obs64.exe", true)];
        assert_eq!(tick(&mut sw, &s, MIC, &both), Some(Source::App { exe: "Discord.exe".into() }));
        assert!(!sw.is_paused());
    }

    #[test]
    fn manual_pick_pauses_until_the_mic_changes() {
        let (mut sw, s) = (Switcher::default(), store());
        assert!(tick(&mut sw, &s, MIC, &[]).is_some());
        sw.manual();
        assert_eq!(tick(&mut sw, &s, MIC, &[]), None);
        assert_eq!(tick(&mut sw, &s, OTHER_MIC, &[]), Some(Source::Fallback), "other mic, no profile: fallback");
    }

    #[test]
    fn manual_before_the_first_tick_pauses_in_the_first_context() {
        let (mut sw, s) = (Switcher::default(), store());
        sw.manual();
        assert_eq!(tick(&mut sw, &s, MIC, &[]), None);
        assert_eq!(tick(&mut sw, &s, MIC, &[]), None);
        assert!(tick(&mut sw, &s, MIC, &[app("Discord.exe", true)]).is_some());
    }

    #[test]
    fn rule_edits_apply_while_not_paused_and_reset_starts_over() {
        let (mut sw, mut s) = (Switcher::default(), store());
        let discord = [app("Discord.exe", true)];
        assert!(tick(&mut sw, &s, MIC, &discord).is_some());
        s.set_app("Discord.exe", "meeting");
        assert!(tick(&mut sw, &s, MIC, &discord).is_some(), "edited rule takes effect");
        sw.manual();
        sw.reset();
        assert!(!sw.is_paused());
        assert!(tick(&mut sw, &s, MIC, &discord).is_some(), "after a restart the pick is sent again");
    }

    #[test]
    fn context_ignores_case_order_and_duplicates() {
        let a = Context::new(None, &[app("OBS64.exe", true), app("Discord.exe", false), app("discord.exe", true)]);
        let b = Context::new(None, &[app("discord.EXE", true), app("obs64.exe", false)]);
        assert_eq!(a, b);
    }

    #[test]
    fn cable_capture_side() {
        assert_eq!(capture_side("CABLE Input (VB-Audio Virtual Cable)"), "CABLE Output (VB-Audio Virtual Cable)");
        assert_eq!(capture_side("Cast Mic"), "Cast Mic");
    }

    #[test]
    fn preset_specs() {
        assert_eq!(preset_spec("Gaming").unwrap(), "gaming");
        assert!(preset_spec("no-such-preset").is_err());
    }
}
