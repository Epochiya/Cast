//! Global hotkeys (SPEC step 7) and the settings file they live in, `%APPDATA%\Cast\settings.json`.
//!
//! Actions: toggle mute, push-to-talk (hold to talk; off unless a key is set), toggle Cast on/off,
//! cycle preset. Keys are registered from Rust with `tauri-plugin-global-shortcut`, so the webview
//! needs no plugin permissions. The UI reads and writes them with `get_hotkeys` / `set_hotkeys`.
//!
//! The settings file is shared with other screens: keys this module doesn't know are kept on save.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{App, AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutEvent, ShortcutState};

use crate::tray;

// ---------- settings ----------

/// Key per action, e.g. "Ctrl+Shift+M". Empty = no hotkey.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub toggle_mute: String,
    /// Hold to talk: while set, Cast Mic is muted except while this key is held.
    pub push_to_talk: String,
    pub toggle_power: String,
    pub cycle_preset: String,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            toggle_mute: "Ctrl+Shift+M".into(),
            push_to_talk: String::new(),
            // Rare three-modifier combos: a global hotkey steals the key from every other app.
            toggle_power: "Ctrl+Alt+Shift+C".into(),
            cycle_preset: "Ctrl+Alt+Shift+P".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub hotkeys: Hotkeys,
    /// Show the small always-on-top "Muted" window while muted.
    pub mute_overlay: bool,
    /// Everything else in settings.json (other screens' settings), kept as is.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { hotkeys: Hotkeys::default(), mute_overlay: true, other: serde_json::Map::new() }
    }
}

pub fn settings_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Cast").join("settings.json"))
}

impl Settings {
    /// Missing or unreadable file = defaults (a broken file is not overwritten until the user saves).
    pub fn load() -> Self {
        settings_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| Self::from_json(&t).ok())
            .unwrap_or_default()
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| e.to_string())
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Re-reads the file and replaces only this module's fields, so a concurrent edit of other keys
    /// (e.g. the Settings screen saving something else) isn't lost.
    pub fn save(&self) -> Result<(), String> {
        let path = settings_path().ok_or("APPDATA is not set")?;
        let mut on_disk = std::fs::read_to_string(&path).ok().and_then(|t| Self::from_json(&t).ok()).unwrap_or_default();
        on_disk.hotkeys = self.hotkeys.clone();
        on_disk.mute_overlay = self.mute_overlay;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(&path, on_disk.to_json()).map_err(|e| format!("{}: {e}", path.display()))
    }
}

// ---------- parsing and validation ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    ToggleMute,
    PushToTalk,
    TogglePower,
    CyclePreset,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Action::ToggleMute => "Toggle mute",
            Action::PushToTalk => "Push to talk",
            Action::TogglePower => "Cast on/off",
            Action::CyclePreset => "Next preset",
        }
    }
}

impl Hotkeys {
    fn bindings(&self) -> [(Action, &str); 4] {
        [
            (Action::ToggleMute, self.toggle_mute.as_str()),
            (Action::PushToTalk, self.push_to_talk.as_str()),
            (Action::TogglePower, self.toggle_power.as_str()),
            (Action::CyclePreset, self.cycle_preset.as_str()),
        ]
    }
}

/// "Ctrl+Shift+M" -> a shortcut. Empty or blank = `None` (no hotkey). Case and spaces don't matter;
/// modifiers: Ctrl/Control, Shift, Alt, Win/Super.
pub fn parse_hotkey(text: &str) -> Result<Option<Shortcut>, String> {
    let cleaned: String = text.split('+').map(str::trim).collect::<Vec<_>>().join("+");
    if cleaned.is_empty() {
        return Ok(None);
    }
    let cleaned = cleaned
        .split('+')
        .map(|p| match p.to_ascii_lowercase().as_str() {
            "win" | "windows" | "meta" => "Super".to_string(),
            _ => p.to_string(),
        })
        .collect::<Vec<_>>()
        .join("+");
    Shortcut::from_str(&cleaned).map(Some).map_err(|e| format!("\"{text}\" isn't a hotkey ({e})"))
}

/// Every non-empty key parses, and no key is used twice.
pub fn validate(h: &Hotkeys) -> Result<Vec<(Action, Shortcut)>, String> {
    let mut out: Vec<(Action, Shortcut)> = Vec::new();
    for (action, text) in h.bindings() {
        let Some(s) = parse_hotkey(text).map_err(|e| format!("{}: {e}", action.label()))? else { continue };
        if let Some((other, _)) = out.iter().find(|(_, o)| o.id() == s.id()) {
            return Err(format!("{} and {} both use {text}", other.label(), action.label()));
        }
        out.push((action, s));
    }
    Ok(out)
}

// ---------- key state ----------

/// Turns raw key events (which repeat Pressed while a key is held) into one press and one release.
#[derive(Debug, Default)]
pub struct Edges {
    held: HashSet<Action>,
}

impl Edges {
    /// `Some(true)` on the first press, `Some(false)` on release, `None` for auto-repeat.
    pub fn feed(&mut self, action: Action, pressed: bool) -> Option<bool> {
        match (pressed, self.held.contains(&action)) {
            (true, false) => {
                self.held.insert(action);
                Some(true)
            }
            (false, true) => {
                self.held.remove(&action);
                Some(false)
            }
            _ => None,
        }
    }
}

/// Mute as the user controls it: a latched mute (hotkey, tray, UI) and push-to-talk.
/// Muted = latched, or push-to-talk is on and its key isn't held.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MuteState {
    pub latched: bool,
    pub ptt_enabled: bool,
    pub ptt_held: bool,
}

impl MuteState {
    pub fn muted(&self) -> bool {
        self.latched || (self.ptt_enabled && !self.ptt_held)
    }

    pub fn toggle(&mut self) {
        self.latched = !self.latched;
    }

    pub fn set_ptt_enabled(&mut self, on: bool) {
        self.ptt_enabled = on;
        self.ptt_held = false;
    }
}

// ---------- runtime ----------

pub struct HotkeyState {
    settings: Mutex<Settings>,
    ids: Mutex<HashMap<u32, Action>>,
    edges: Mutex<Edges>,
    /// Keys that couldn't be registered (usually taken by another app).
    errors: Mutex<Vec<String>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Installs the plugin and registers the saved keys. Call after `tray::init`.
pub fn init(app: &mut App) -> tauri::Result<()> {
    app.handle().plugin(tauri_plugin_global_shortcut::Builder::new().with_handler(on_shortcut).build())?;
    app.manage(HotkeyState {
        settings: Mutex::new(Settings::load()),
        ids: Mutex::new(HashMap::new()),
        edges: Mutex::new(Edges::default()),
        errors: Mutex::new(Vec::new()),
    });
    register_all(app.handle());
    Ok(())
}

/// Whether the "Muted" overlay is wanted (default on).
pub fn overlay_enabled(app: &AppHandle) -> bool {
    app.try_state::<HotkeyState>().map(|s| lock(&s.settings).mute_overlay).unwrap_or(true)
}

/// The push-to-talk key as typed, if one is active.
pub fn push_to_talk_key(app: &AppHandle) -> Option<String> {
    let st = app.try_state::<HotkeyState>()?;
    let ptt_registered = lock(&st.ids).values().any(|a| *a == Action::PushToTalk);
    ptt_registered.then(|| lock(&st.settings).hotkeys.push_to_talk.clone())
}

fn register_all(app: &AppHandle) {
    let Some(st) = app.try_state::<HotkeyState>() else { return };
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let hotkeys = lock(&st.settings).hotkeys.clone();
    let mut ids = HashMap::new();
    let mut errors = Vec::new();
    for (action, text) in hotkeys.bindings() {
        match parse_hotkey(text) {
            Ok(None) => {}
            Ok(Some(s)) if ids.contains_key(&s.id()) => errors.push(format!("{}: {text} is already used", action.label())),
            Ok(Some(s)) => match gs.register(s) {
                Ok(()) => {
                    ids.insert(s.id(), action);
                }
                Err(e) => errors.push(format!("{}: can't use {text} ({e}); another app may own it", action.label())),
            },
            Err(e) => errors.push(format!("{}: {e}", action.label())),
        }
    }
    let ptt = ids.values().any(|a| *a == Action::PushToTalk);
    *lock(&st.ids) = ids;
    *lock(&st.errors) = errors;
    *lock(&st.edges) = Edges::default();
    tray::update(app, |s| s.mute.set_ptt_enabled(ptt));
}

fn on_shortcut(app: &AppHandle, shortcut: &Shortcut, event: ShortcutEvent) {
    let Some(st) = app.try_state::<HotkeyState>() else { return };
    let Some(action) = lock(&st.ids).get(&shortcut.id()).copied() else { return };
    let Some(pressed) = lock(&st.edges).feed(action, event.state() == ShortcutState::Pressed) else { return };
    match (action, pressed) {
        (Action::PushToTalk, held) => tray::update(app, |s| s.mute.ptt_held = held),
        (Action::ToggleMute, true) => tray::update(app, |s| s.mute.toggle()),
        (Action::TogglePower, true) => tray::toggle_power(app),
        (Action::CyclePreset, true) => tray::cycle_preset(app),
        _ => {}
    }
}

// ---------- commands ----------

#[derive(Serialize)]
pub struct HotkeySettings {
    hotkeys: Hotkeys,
    mute_overlay: bool,
    /// Problems registering keys, e.g. a key another app already owns. Empty when all is well.
    errors: Vec<String>,
}

#[tauri::command]
pub fn get_hotkeys(app: AppHandle) -> HotkeySettings {
    let st = app.state::<HotkeyState>();
    let s = lock(&st.settings).clone();
    let errors = lock(&st.errors).clone();
    HotkeySettings { hotkeys: s.hotkeys, mute_overlay: s.mute_overlay, errors }
}

/// Validates, saves to settings.json and re-registers. `mute_overlay` unchanged if omitted.
#[tauri::command]
pub fn set_hotkeys(app: AppHandle, hotkeys: Hotkeys, mute_overlay: Option<bool>) -> Result<HotkeySettings, String> {
    validate(&hotkeys)?;
    {
        let st = app.state::<HotkeyState>();
        let mut s = lock(&st.settings);
        s.hotkeys = hotkeys;
        if let Some(o) = mute_overlay {
            s.mute_overlay = o;
        }
        s.save()?;
    }
    register_all(&app);
    tray::update(&app, |_| {});
    Ok(get_hotkeys(app))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_hotkeys() {
        assert!(parse_hotkey("Ctrl+Shift+M").unwrap().is_some());
        assert_eq!(parse_hotkey("ctrl + shift + m").unwrap(), parse_hotkey("Ctrl+Shift+M").unwrap());
        assert!(parse_hotkey("Ctrl+Alt+Shift+C").unwrap().is_some());
        assert!(parse_hotkey("F13").unwrap().is_some());
        assert!(parse_hotkey("Win+F9").unwrap().is_some());
        assert_eq!(parse_hotkey("").unwrap(), None);
        assert_eq!(parse_hotkey("   ").unwrap(), None);
        assert!(parse_hotkey("Ctrl+").is_err());
        assert!(parse_hotkey("Ctrl+Shift+NotAKey").is_err());
    }

    #[test]
    fn defaults_are_valid_and_ptt_is_off() {
        let h = Hotkeys::default();
        assert!(h.push_to_talk.is_empty());
        let bound = validate(&h).unwrap();
        assert_eq!(bound.len(), 3);
        assert!(bound.iter().all(|(a, _)| *a != Action::PushToTalk));
    }

    #[test]
    fn duplicate_keys_are_rejected() {
        let h = Hotkeys { push_to_talk: "ctrl+shift+m".into(), ..Hotkeys::default() };
        let err = validate(&h).unwrap_err();
        assert!(err.contains("Toggle mute") && err.contains("Push to talk"), "{err}");
        let h = Hotkeys { cycle_preset: "Ctrl+Bogus".into(), ..Hotkeys::default() };
        assert!(validate(&h).unwrap_err().starts_with("Next preset"));
    }

    #[test]
    fn settings_round_trip_and_keep_other_keys() {
        let text = r#"{"hotkeys":{"push_to_talk":"F13"},"theme":"dark","startup":{"minimized":true}}"#;
        let s = Settings::from_json(text).unwrap();
        assert_eq!(s.hotkeys.push_to_talk, "F13");
        assert_eq!(s.hotkeys.toggle_mute, "Ctrl+Shift+M", "missing keys take defaults");
        assert!(s.mute_overlay);
        let back = Settings::from_json(&s.to_json()).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.other["theme"], "dark");
        assert_eq!(back.other["startup"]["minimized"], true);
        assert_eq!(Settings::from_json("{}").unwrap(), Settings::default());
        assert!(Settings::from_json("[").is_err());
    }

    #[test]
    fn key_repeat_is_one_press() {
        let mut e = Edges::default();
        assert_eq!(e.feed(Action::ToggleMute, true), Some(true));
        assert_eq!(e.feed(Action::ToggleMute, true), None);
        assert_eq!(e.feed(Action::ToggleMute, true), None);
        assert_eq!(e.feed(Action::ToggleMute, false), Some(false));
        assert_eq!(e.feed(Action::ToggleMute, false), None);
        assert_eq!(e.feed(Action::PushToTalk, true), Some(true), "actions are independent");
    }

    #[test]
    fn push_to_talk_state_machine() {
        let mut m = MuteState::default();
        assert!(!m.muted());
        m.set_ptt_enabled(true);
        assert!(m.muted(), "push-to-talk: muted until the key is held");
        m.ptt_held = true;
        assert!(!m.muted());
        m.ptt_held = false;
        assert!(m.muted());

        // The latched mute wins even while talking.
        m.ptt_held = true;
        m.toggle();
        assert!(m.muted());
        m.toggle();
        assert!(!m.muted());

        // Turning push-to-talk off unmutes (unless latched); re-enabling forgets a stale "held".
        m.set_ptt_enabled(false);
        assert!(!m.muted());
        m.ptt_held = true;
        m.set_ptt_enabled(true);
        assert!(m.muted());
    }

    #[test]
    fn hotkey_presses_drive_mute() {
        let mut e = Edges::default();
        let mut m = MuteState::default();
        // Toggle key held down with auto-repeat: one toggle.
        for pressed in [true, true, true, false] {
            if e.feed(Action::ToggleMute, pressed) == Some(true) {
                m.toggle();
            }
        }
        assert!(m.muted());
        for pressed in [true, false] {
            if e.feed(Action::ToggleMute, pressed) == Some(true) {
                m.toggle();
            }
        }
        assert!(!m.muted());
    }
}
