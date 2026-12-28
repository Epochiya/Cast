//! Automatic presets in the app (SPEC §6): an app rule when an app with a rule is using Cast Mic, else what
//! the user had on before (unlike `cast run --auto`, which then uses the mic's profile or the fallback).
//!
//! Opt-in (`set_auto`, saved as `auto_presets` in `%APPDATA%\Cast\settings.json`). While the engine runs, a
//! background thread checks about once a second which apps are recording Cast Mic and which mic Cast
//! uses, and when the pick changes it sends the settings through the host and emits `auto-switch`.
//!
//! Manual choice wins: picking a preset by hand (UI, tray, hotkey) or editing the chain pauses auto
//! until the set of apps using Cast Mic or the mic changes; then auto decides again.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use cast_engine::profiles::{self, AppUse, Decision, ProfileStore, Source};
use cast_engine::winaudio::{self, MicApp, OpenApp};
use cast_engine::ChainParams;
use serde::Serialize;
use tauri::{App, AppHandle, Emitter, Manager};

use crate::host;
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
    /// The pause is only because of the raw mic; it ends with it.
    for_bypass: bool,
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
                    self.for_bypass = false;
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
        self.for_bypass = false;
    }

    /// The raw mic was switched on or off by hand. On is a choice like any other: auto waits. Off again
    /// (comparing before and after) carries on as before, unless a preset was picked meanwhile.
    pub fn bypass(&mut self, on: bool) {
        if on && self.paused.is_none() {
            self.paused = Some(self.last.clone());
            self.for_bypass = true;
        } else if !on && self.for_bypass {
            self.paused = None;
            self.for_bypass = false;
        }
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
    /// "app", or "back" when the user's own settings are on again.
    source: &'static str,
    /// What's running now, e.g. "Gaming".
    label: String,
    /// Why, e.g. "Discord.exe is using Cast Mic -> gaming".
    reason: String,
    /// Set when a rule's preset couldn't be loaded and a fallback was used.
    warning: Option<String>,
}

pub struct AutoState {
    enabled: AtomicBool,
    switcher: Mutex<Switcher>,
    active: Mutex<Option<SwitchDto>>,
    /// The user's own settings and whether they had the raw mic on, while an app's rule has replaced them.
    home: Mutex<Option<(ChainParams, bool)>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn init(app: &mut App) {
    app.manage(AutoState {
        enabled: AtomicBool::new(load_enabled()),
        switcher: Mutex::new(Switcher::default()),
        active: Mutex::new(None),
        home: Mutex::new(None),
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
        // What was just picked is the user's own now.
        if lock(&st.home).take().is_some() {
            *lock(&st.active) = None;
            let _ = app.emit("auto-switch", None::<SwitchDto>);
        }
    }
}

/// The user's own (settings, raw mic), if an app's rule has replaced them for now.
pub fn home(app: &AppHandle) -> Option<(ChainParams, bool)> {
    app.try_state::<AutoState>().and_then(|st| *lock(&st.home))
}

/// The app is gone (or switching is off): back to the user's own settings.
fn go_back(app: &AppHandle, st: &AutoState) {
    *lock(&st.active) = None;
    let Some((own, bypassed)) = lock(&st.home).take() else { return };
    tray::use_params(app, &own, bypassed);
    let _ = app.emit("auto-switch", SwitchDto { source: "back", label: String::new(), reason: String::new(), warning: None });
}

/// Hook: the raw mic was switched on or off by hand (`set_bypass`).
pub fn bypassed(app: &AppHandle, on: bool) {
    if let Some(st) = app.try_state::<AutoState>() {
        lock(&st.switcher).bypass(on);
    }
}

/// Hook: the engine started or stopped.
pub fn engine_changed(app: &AppHandle) {
    if let Some(st) = app.try_state::<AutoState>() {
        let (running, bypassed) = tray::running_state(app);
        let mut sw = lock(&st.switcher);
        sw.reset();
        if bypassed {
            sw.bypass(true); // still on the raw mic, by hand
        }
        drop(sw);
        // A restart (another device) keeps the user's own settings for later; a stop brings them back.
        if running {
            *lock(&st.active) = None;
        } else {
            go_back(app, &st);
        }
    }
}

fn run(app: AppHandle) {
    let own_pid = std::process::id();
    // Resolved once per input name.
    let mut mic: Option<(String, Option<String>)> = None;
    loop {
        thread::sleep(Duration::from_secs(1));
        let Some(st) = app.try_state::<AutoState>() else { continue };
        let Some((input, output)) = tray::engine_devices(&app) else {
            mic = None;
            continue;
        };

        if mic.as_ref().map(|(n, _)| n) != Some(&input) {
            let id = winaudio::find_capture(Some(&input)).map(|(id, _)| id);
            mic = Some((input.clone(), id));
        }
        let mic_id = mic.as_ref().and_then(|(_, id)| id.clone());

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
        if !matches!(decision.source, Source::App { .. }) {
            go_back(&app, &st);
            continue;
        }
        let (params, warning) = profiles::resolve(&store, mic_id.as_deref(), &decision);
        {
            let mut home = lock(&st.home);
            *home = home.take().or_else(|| tray::last_start(&app).map(|(_, own)| (own, tray::running_state(&app).1)));
        }
        let dto = switch_dto(&decision, &params, warning);
        *lock(&st.active) = Some(dto.clone());
        let _ = app.emit("auto-switch", dto); // before the switch: the window notes what was on
        tray::use_preset(&app, &params); // not a pick by hand
    }
}

fn switch_dto(d: &Decision, params: &ChainParams, warning: Option<String>) -> SwitchDto {
    let label = host::presets().into_iter().find(|p| p.params == *params).map_or_else(|| "Custom preset".into(), |p| p.label);
    SwitchDto { source: "app", label, reason: d.describe(), warning }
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
    if crate::styles::is_own(preset) {
        return crate::styles::spec(preset);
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
    if !enabled {
        go_back(&app, &st);
    }
    get_profiles(app.clone())
}

/// An app that could get a rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppDto {
    /// What an app rule needs, e.g. "Discord.exe".
    exe: String,
    /// What to show, e.g. "Discord".
    name: String,
    /// It records from a microphone right now.
    using_mic: bool,
}

/// One entry per app, whatever number of processes and mics it uses; the ones using a mic first.
fn app_list(on_mic: Vec<MicApp>, open: Vec<OpenApp>, own_pid: u32) -> Vec<AppDto> {
    let on_mic = on_mic.into_iter().map(|a| (a.pid, a.exe, a.name, true));
    let open = open.into_iter().map(|a| (a.pid, a.exe, a.name, false));
    let mut out: Vec<AppDto> = Vec::new();
    for (_, exe, name, using_mic) in on_mic.chain(open).filter(|a| a.0 != own_pid) {
        if !out.iter().any(|o| o.exe.eq_ignore_ascii_case(&exe)) {
            out.push(AppDto { exe, name, using_mic });
        }
    }
    out.sort_by_key(|a| (!a.using_mic, a.name.to_lowercase()));
    out
}

/// The apps that are open or using a microphone. Off the main thread: it asks every audio device.
#[tauri::command(async)]
pub fn list_apps() -> Vec<AppDto> {
    app_list(winaudio::mic_apps(), winaudio::open_apps(), std::process::id())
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

    #[test]
    fn open_apps_are_listed_once_with_mic_users_first() {
        let mic = |pid, exe: &str, name: &str| MicApp { pid, exe: exe.into(), name: name.into(), mic: "Mic".into() };
        let open = |pid, exe: &str, name: &str| OpenApp { pid, exe: exe.into(), name: name.into() };
        let list = app_list(
            vec![mic(3, "discord.exe", "Discord"), mic(2, "Discord.exe", "Discord"), mic(99, "CastApp.exe", "Cast")],
            vec![open(5, "steam.exe", "Steam"), open(3, "Discord.exe", "Discord"), open(6, "cs2.exe", "Counter-Strike 2"), open(99, "CastApp.exe", "Cast")],
            99,
        );
        let short: Vec<_> = list.iter().map(|a| (a.name.as_str(), a.using_mic)).collect();
        assert_eq!(short, [("Discord", true), ("Counter-Strike 2", false), ("Steam", false)], "Cast itself left out");
    }

    #[test]
    fn comparing_with_the_raw_mic_does_not_stop_auto() {
        let (mut sw, s) = (Switcher::default(), store());
        let discord = [app("Discord.exe", true)];
        assert!(tick(&mut sw, &s, MIC, &discord).is_some());
        sw.bypass(true);
        assert!(sw.is_paused());
        assert_eq!(tick(&mut sw, &s, MIC, &discord), None, "the raw mic stays on");
        sw.bypass(false);
        assert!(!sw.is_paused());
        assert_eq!(tick(&mut sw, &s, MIC, &discord), None, "same pick as before: nothing to send");
        // After a preset picked by hand, comparing must not wake auto up.
        sw.manual();
        sw.bypass(true);
        sw.bypass(false);
        assert!(sw.is_paused());
        // Left on the raw mic: a new app counts as a change, as after any pick by hand.
        sw.reset();
        assert!(tick(&mut sw, &s, MIC, &[]).is_some());
        sw.bypass(true);
        assert!(tick(&mut sw, &s, MIC, &discord).is_some());
        assert!(!sw.is_paused());
    }
}
