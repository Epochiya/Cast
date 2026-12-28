//! Per-mic profiles and per-app presets (SPEC §6), stored in `%APPDATA%\Cast\profiles.json`, and the
//! switcher that picks which settings to run.
//!
//! Precedence: an app rule for an app using Cast Mic, else the mic's own profile (its Mic Scan preset),
//! else the fallback preset. Plain logic only: the caller (the control thread) supplies the current mic id
//! and the apps, and applies the result with `Engine::set_params`. Nothing here touches audio threads.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{ChainParams, Result, PRESET_NAMES};

/// Default fallback when the file doesn't name one.
pub const DEFAULT_FALLBACK: &str = "podcast";

/// The whole `profiles.json`. Every field has a default, so older or hand-written files keep loading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileStore {
    /// File format version, for future migrations.
    pub version: u32,
    /// Preset spec used when no app rule and no mic profile applies: a built-in name or a file path.
    pub fallback: String,
    /// Per mic, keyed by the Windows endpoint id (stable across reboots and renames).
    pub mics: BTreeMap<String, MicProfile>,
    /// Per app, keyed by exe name as typed (e.g. "Discord.exe"); matched without regard to case.
    /// Value: a built-in preset name or a preset file path.
    pub apps: BTreeMap<String, String>,
}

impl Default for ProfileStore {
    fn default() -> Self {
        Self { version: 1, fallback: DEFAULT_FALLBACK.into(), mics: BTreeMap::new(), apps: BTreeMap::new() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MicProfile {
    /// Friendly name when the profile was saved, for display and for finding it by name.
    pub name: String,
    /// The tuned settings (from Mic Scan, or a preset the user assigned).
    pub params: ChainParams,
}

/// `%APPDATA%\Cast\profiles.json` (falls back to `.\Cast\profiles.json` if APPDATA isn't set).
pub fn default_path() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("Cast").join("profiles.json")
}

impl ProfileStore {
    /// Loads `path`; a missing file is an empty store, a broken one is an error (never silently replaced).
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_json(&text).map_err(|e| format!("{}: {e}", path.display()).into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display()).into()),
        }
    }

    /// Writes `path`, creating its folder; writes a temp file first so a crash can't leave half a file.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, self.to_json())?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn from_json(text: &str) -> std::result::Result<Self, String> {
        serde_json::from_str(text).map_err(|e| e.to_string())
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Saves a mic's settings (what Mic Scan calls after tuning). Replaces any earlier profile for `id`.
    pub fn set_mic(&mut self, id: &str, name: &str, params: ChainParams) {
        self.mics.insert(id.to_string(), MicProfile { name: name.to_string(), params });
    }

    /// Removes mic profiles whose id equals `query` or whose name contains it (any case). Returns how many.
    pub fn remove_mic(&mut self, query: &str) -> usize {
        let before = self.mics.len();
        let q = query.to_lowercase();
        self.mics.retain(|id, m| id != query && !m.name.to_lowercase().contains(&q));
        before - self.mics.len()
    }

    /// Sets the preset for an app, replacing a rule for the same exe in any letter case.
    pub fn set_app(&mut self, exe: &str, preset: &str) {
        self.remove_app(exe);
        self.apps.insert(exe.to_string(), preset.to_string());
    }

    /// Removes the rule for `exe` (any case, ".exe" optional). Returns whether one existed.
    pub fn remove_app(&mut self, exe: &str) -> bool {
        let before = self.apps.len();
        self.apps.retain(|k, _| !exe_matches(k, exe) && !exe_matches(exe, k));
        before != self.apps.len()
    }

    /// The rule for an exe, if any: (rule key, preset spec).
    pub fn app_rule(&self, exe: &str) -> Option<(&str, &str)> {
        self.apps.iter().find(|(k, _)| exe_matches(k, exe)).map(|(k, v)| (k.as_str(), v.as_str()))
    }
}

/// Whether an app rule key matches a running exe name: case-insensitive, and a rule without an
/// extension ("discord") also matches "Discord.exe".
pub fn exe_matches(rule: &str, exe: &str) -> bool {
    let (rule, exe) = (rule.trim().to_lowercase(), exe.trim().to_lowercase());
    if rule.is_empty() {
        return false;
    }
    rule == exe || (!rule.contains('.') && exe.strip_suffix(".exe") == Some(rule.as_str()))
}

/// An app seen on the output device, as the switcher needs it (see `winaudio::AppSession`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUse {
    pub exe: String,
    /// Streaming right now (an active session), as opposed to just having the device open.
    pub active: bool,
}

/// Why a preset was chosen.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// An app rule: the exe that's using Cast Mic.
    App { exe: String },
    /// The current mic's profile.
    Mic { name: String },
    /// Nothing else applied.
    Fallback,
}

/// What the switcher picked, before loading anything.
#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    /// A preset spec (built-in name or file path).
    Spec(String),
    /// A mic profile's stored settings.
    Params(ChainParams),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub source: Source,
    pub pick: Pick,
}

impl Decision {
    /// One line for logs, e.g. "app Discord.exe -> gaming".
    pub fn describe(&self) -> String {
        let what = match &self.pick {
            Pick::Spec(s) => s.clone(),
            Pick::Params(_) => "its saved settings".into(),
        };
        match &self.source {
            Source::App { exe } => format!("{exe} is using Cast Mic -> {what}"),
            Source::Mic { name } => format!("mic profile for {name} -> {what}"),
            Source::Fallback => format!("no app rule or mic profile -> fallback {what}"),
        }
    }
}

/// Picks what to run. Apps that are actively streaming win over apps that only hold the device open;
/// among equals the first by exe name (any case), so the choice doesn't flicker with session order.
pub fn decide(store: &ProfileStore, mic_id: Option<&str>, apps: &[AppUse]) -> Decision {
    let mut ordered: Vec<&AppUse> = apps.iter().collect();
    ordered.sort_by(|a, b| b.active.cmp(&a.active).then_with(|| a.exe.to_lowercase().cmp(&b.exe.to_lowercase())));
    for app in ordered {
        if let Some((_, spec)) = store.app_rule(&app.exe) {
            return Decision { source: Source::App { exe: app.exe.clone() }, pick: Pick::Spec(spec.to_string()) };
        }
    }
    if let Some(m) = mic_id.and_then(|id| store.mics.get(id)) {
        return Decision { source: Source::Mic { name: m.name.clone() }, pick: Pick::Params(m.params) };
    }
    let fallback = if store.fallback.trim().is_empty() { DEFAULT_FALLBACK } else { store.fallback.as_str() };
    Decision { source: Source::Fallback, pick: Pick::Spec(fallback.to_string()) }
}

/// A preset spec as settings: a built-in name, else a JSON preset file.
pub fn load_spec(spec: &str) -> Result<ChainParams> {
    if let Some(p) = ChainParams::preset(spec) {
        return Ok(p);
    }
    let path = Path::new(spec);
    if !path.is_file() {
        return Err(format!("\"{spec}\" is not a preset ({}) or a file", PRESET_NAMES.join(", ")).into());
    }
    let text = std::fs::read_to_string(path)?;
    ChainParams::from_json(&text).map_err(|e| format!("{}: {e}", path.display()).into())
}

/// Turns a decision into settings. If an app rule's or the fallback's file can't be loaded, falls back
/// to the next level (mic profile, then the built-in default) and returns the error as a warning.
pub fn resolve(store: &ProfileStore, mic_id: Option<&str>, decision: &Decision) -> (ChainParams, Option<String>) {
    let spec = match &decision.pick {
        Pick::Params(p) => return (*p, None),
        Pick::Spec(s) => s,
    };
    match load_spec(spec) {
        Ok(p) => (p, None),
        Err(e) => {
            let next = match decision.source {
                Source::App { .. } => mic_id.and_then(|id| store.mics.get(id)).map(|m| m.params),
                _ => None,
            };
            let params = next.unwrap_or_else(|| ChainParams::preset(DEFAULT_FALLBACK).unwrap_or_default());
            (params, Some(format!("can't load {spec}: {e}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEVIOSA: &str = "{0.0.1.00000000}.{11111111-1111-1111-1111-111111111111}";
    const REALTEK: &str = "{0.0.1.00000000}.{22222222-2222-2222-2222-222222222222}";

    fn app(exe: &str, active: bool) -> AppUse {
        AppUse { exe: exe.into(), active }
    }

    fn tuned(gain: f32) -> ChainParams {
        ChainParams { input_gain_db: gain, ..ChainParams::default() }
    }

    fn store() -> ProfileStore {
        let mut s = ProfileStore::default();
        s.set_mic(LEVIOSA, "Microphone (Fantech Leviosa)", tuned(6.0));
        s.set_app("Discord.exe", "gaming");
        s.set_app("obs64.exe", "streamer");
        s
    }

    #[test]
    fn app_rule_beats_mic_profile() {
        let d = decide(&store(), Some(LEVIOSA), &[app("Discord.exe", true)]);
        assert_eq!(d.source, Source::App { exe: "Discord.exe".into() });
        assert_eq!(d.pick, Pick::Spec("gaming".into()));
    }

    #[test]
    fn mic_profile_when_no_app_matches() {
        let d = decide(&store(), Some(LEVIOSA), &[app("chrome.exe", true)]);
        assert_eq!(d.source, Source::Mic { name: "Microphone (Fantech Leviosa)".into() });
        assert_eq!(d.pick, Pick::Params(tuned(6.0)));
    }

    #[test]
    fn fallback_when_nothing_applies() {
        let d = decide(&store(), Some(REALTEK), &[]);
        assert_eq!(d.source, Source::Fallback);
        assert_eq!(d.pick, Pick::Spec("podcast".into()));
        let d = decide(&store(), None, &[app("chrome.exe", false)]);
        assert_eq!(d.source, Source::Fallback);
        let mut s = store();
        s.fallback = "meeting".into();
        assert_eq!(decide(&s, None, &[]).pick, Pick::Spec("meeting".into()));
        s.fallback = "  ".into();
        assert_eq!(decide(&s, None, &[]).pick, Pick::Spec("podcast".into()));
    }

    #[test]
    fn active_app_beats_idle_app_then_name_order() {
        let s = store();
        let d = decide(&s, None, &[app("Discord.exe", false), app("obs64.exe", true)]);
        assert_eq!(d.source, Source::App { exe: "obs64.exe".into() });
        // Both active: alphabetical, regardless of session order.
        let a = decide(&s, None, &[app("obs64.exe", true), app("Discord.exe", true)]);
        let b = decide(&s, None, &[app("Discord.exe", true), app("obs64.exe", true)]);
        assert_eq!(a, b);
        assert_eq!(a.source, Source::App { exe: "Discord.exe".into() });
        // An idle app with a rule still beats the mic profile.
        let d = decide(&s, Some(LEVIOSA), &[app("discord.exe", false)]);
        assert_eq!(d.pick, Pick::Spec("gaming".into()));
    }

    #[test]
    fn exe_matching() {
        assert!(exe_matches("Discord.exe", "discord.EXE"));
        assert!(exe_matches("discord", "Discord.exe"));
        assert!(!exe_matches("discord", "DiscordPTB.exe"));
        assert!(!exe_matches("obs64.exe", "obs32.exe"));
        assert!(!exe_matches("", "x.exe"));
        assert!(!exe_matches("discord.exe", "discord"));
    }

    #[test]
    fn editing_rules() {
        let mut s = store();
        s.set_app("DISCORD.EXE", "meeting");
        assert_eq!(s.apps.len(), 2, "same exe in another case replaces the rule");
        assert_eq!(s.app_rule("discord.exe"), Some(("DISCORD.EXE", "meeting")));
        assert!(s.remove_app("discord"));
        assert!(!s.remove_app("discord.exe"));
        assert_eq!(s.apps.len(), 1);
        assert_eq!(s.remove_mic("leviosa"), 1);
        assert_eq!(s.remove_mic("leviosa"), 0);
        s.set_mic(REALTEK, "Microphone Array (Realtek(R) Audio)", tuned(1.0));
        assert_eq!(s.remove_mic(REALTEK), 1);
        assert!(s.mics.is_empty());
    }

    #[test]
    fn json_round_trip_and_old_files() {
        let s = store();
        assert_eq!(ProfileStore::from_json(&s.to_json()).unwrap(), s);
        // Empty and partial files load with defaults.
        let empty = ProfileStore::from_json("{}").unwrap();
        assert_eq!(empty, ProfileStore::default());
        let partial = ProfileStore::from_json(r#"{"apps":{"Discord.exe":"gaming"},"mics":{"x":{"name":"Mic"}}}"#).unwrap();
        assert_eq!(partial.fallback, "podcast");
        assert_eq!(partial.mics["x"].params, ChainParams::default());
        // Unknown fields (from a newer Cast) don't break loading.
        assert!(ProfileStore::from_json(r#"{"version":9,"future":true}"#).is_ok());
        assert!(ProfileStore::from_json("not json").is_err());
    }

    #[test]
    fn load_and_save_files() {
        let dir = std::env::temp_dir().join(format!("cast-profiles-test-{}", std::process::id()));
        let path = dir.join("sub").join("profiles.json");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(ProfileStore::load(&path).unwrap(), ProfileStore::default(), "missing file = empty store");
        let s = store();
        s.save(&path).unwrap();
        assert_eq!(ProfileStore::load(&path).unwrap(), s);
        std::fs::write(&path, "{broken").unwrap();
        assert!(ProfileStore::load(&path).is_err(), "a broken file is reported, not replaced");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolving_specs() {
        let s = store();
        let d = decide(&s, Some(LEVIOSA), &[app("Discord.exe", true)]);
        let (p, warn) = resolve(&s, Some(LEVIOSA), &d);
        assert_eq!(p, ChainParams::preset("gaming").unwrap());
        assert!(warn.is_none());

        let d = decide(&s, Some(LEVIOSA), &[]);
        assert_eq!(resolve(&s, Some(LEVIOSA), &d), (tuned(6.0), None));

        // A preset file that's gone: fall to the mic profile and warn.
        let mut s2 = s.clone();
        s2.set_app("Discord.exe", "C:\\nope\\missing-preset.json");
        let d = decide(&s2, Some(LEVIOSA), &[app("Discord.exe", true)]);
        let (p, warn) = resolve(&s2, Some(LEVIOSA), &d);
        assert_eq!(p, tuned(6.0));
        assert!(warn.unwrap().contains("missing-preset.json"));
        // ...or to the built-in default when there's no mic profile.
        let (p, warn) = resolve(&s2, Some(REALTEK), &d);
        assert_eq!(p, ChainParams::preset("podcast").unwrap());
        assert!(warn.is_some());

        // A preset file that exists is loaded.
        let file = std::env::temp_dir().join(format!("cast-preset-test-{}.json", std::process::id()));
        std::fs::write(&file, tuned(-3.0).to_json()).unwrap();
        s2.set_app("Discord.exe", &file.to_string_lossy());
        let (p, warn) = resolve(&s2, None, &decide(&s2, None, &[app("Discord.exe", true)]));
        assert_eq!((p, warn), (tuned(-3.0), None));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn descriptions() {
        let d = decide(&store(), None, &[app("Discord.exe", true)]);
        assert_eq!(d.describe(), "Discord.exe is using Cast Mic -> gaming");
        assert!(decide(&store(), Some(LEVIOSA), &[]).describe().starts_with("mic profile for Microphone (Fantech"));
    }
}
