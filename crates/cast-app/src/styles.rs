//! The user's own styles, and which styles the wheel on Home shows.
//!
//! `%APPDATA%\Cast\styles.json` has the names, icons and the wheel; the sound of each style is a normal
//! preset file, `styles\<id>.json`, so per-app rules can point at it like at any other preset file.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use cast_engine::profiles::{self, ProfileStore};
use cast_engine::ChainParams;
use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::hotkeys;

const PREFIX: &str = "style-";
const WHEEL_MAX: usize = 8;
const NAME_MAX: usize = 20;
/// Names the ready-made styles have.
const TAKEN: [&str; 7] = ["My mic", "Podcast", "Natural", "Gaming", "Streamer", "Meeting", "Off"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub id: String,
    pub name: String,
    #[serde(default)]
    icon: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Styles {
    /// Preset ids, in the order they are shown.
    pub wheel: Vec<String>,
    pub styles: Vec<Style>,
}

impl Default for Styles {
    fn default() -> Self {
        Self { wheel: ["my-mic", "podcast", "gaming"].map(String::from).to_vec(), styles: Vec::new() }
    }
}

#[derive(Serialize)]
pub struct Saved {
    id: String,
    styles: Styles,
}

pub fn is_own(id: &str) -> bool {
    id.starts_with(PREFIX)
}

fn dir() -> Result<PathBuf, String> {
    let settings = hotkeys::settings_path().ok_or("APPDATA is not set")?;
    Ok(settings.with_file_name("styles"))
}

fn index(dir: &Path) -> PathBuf {
    dir.with_file_name("styles.json")
}

fn file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

/// Writes a temp file first, so a crash can't leave half a file.
fn write(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path)).map_err(|e| format!("{}: {e}", path.display()))
}

impl Styles {
    /// No file yet = the defaults. A file that can't be read is an error, so that saving never
    /// replaces it with an empty list.
    fn load(dir: &Path) -> Result<Self, String> {
        let path = index(dir);
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    fn save(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        write(&index(dir), &serde_json::to_string_pretty(self).map_err(|e| e.to_string())?)
    }

    /// Adds a style (`id: None`) or changes one. A new one goes on the wheel while there is room.
    fn put(&mut self, id: Option<String>, name: &str, icon: String, new_id: String) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > NAME_MAX {
            return Err(format!("A style's name needs 1 to {NAME_MAX} characters."));
        }
        let same = |other: &str| other.to_lowercase() == name.to_lowercase();
        if TAKEN.iter().any(|t| same(t)) || self.styles.iter().any(|s| same(&s.name) && Some(&s.id) != id.as_ref()) {
            return Err("You already have a style with this name.".into());
        }
        if let Some(id) = id {
            let s = self.styles.iter_mut().find(|s| s.id == id).ok_or("That style doesn't exist any more.")?;
            s.name = name.into();
            s.icon = icon;
            return Ok(id);
        }
        self.styles.push(Style { id: new_id.clone(), name: name.into(), icon });
        if self.wheel.len() < WHEEL_MAX {
            self.wheel.push(new_id.clone());
        }
        Ok(new_id)
    }

    fn set_wheel(&mut self, ids: Vec<String>) -> Result<(), String> {
        let mut wheel: Vec<String> = Vec::new();
        for id in ids {
            let known = id == "my-mic"
                || self.styles.iter().any(|s| s.id == id)
                || (id != "off" && cast_engine::PRESET_NAMES.contains(&id.as_str()));
            if known && !wheel.contains(&id) {
                wheel.push(id);
            }
        }
        if wheel.is_empty() || wheel.len() > WHEEL_MAX {
            return Err(format!("The wheel needs 1 to {WHEEL_MAX} styles."));
        }
        self.wheel = wheel;
        Ok(())
    }

    fn remove(&mut self, id: &str) -> bool {
        let before = self.styles.len();
        self.styles.retain(|s| s.id != id);
        self.wheel.retain(|w| w != id);
        if self.wheel.is_empty() {
            self.wheel.push(profiles::DEFAULT_FALLBACK.into());
        }
        self.styles.len() != before
    }
}

fn save_in(dir: &Path, id: Option<String>, name: &str, icon: String, params: &ChainParams) -> Result<Saved, String> {
    let mut styles = Styles::load(dir)?;
    let millis = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let id = styles.put(id, name, icon, format!("{PREFIX}{millis}"))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    write(&file(dir, &id), &params.to_json())?;
    styles.save(dir)?;
    Ok(Saved { id, styles })
}

fn load() -> Styles {
    dir().and_then(|d| Styles::load(&d)).unwrap_or_default()
}

/// Preset ids on the wheel, for the next-style hotkey.
pub fn wheel() -> Vec<String> {
    load().wheel
}

/// The user's styles with their settings; one whose file is gone or broken is left out.
pub fn presets() -> Vec<(Style, ChainParams)> {
    let Ok(dir) = dir() else { return Vec::new() };
    let read = |id: &str| ChainParams::from_json(&std::fs::read_to_string(file(&dir, id)).ok()?).ok();
    load().styles.into_iter().filter_map(|s| read(&s.id).map(|p| (s, p))).collect()
}

/// What a per-app rule stores for one of the user's styles.
pub fn spec(id: &str) -> Result<String, String> {
    if !load().styles.iter().any(|s| s.id == id) {
        return Err("That style doesn't exist any more.".into());
    }
    Ok(file(&dir()?, id).to_string_lossy().into_owned())
}

// ---------- commands ----------

#[tauri::command]
pub fn get_styles() -> Result<Styles, String> {
    Styles::load(&dir()?)
}

#[tauri::command]
pub fn save_style(
    app: AppHandle,
    id: Option<String>,
    name: String,
    icon: String,
    params: ChainParams,
) -> Result<Saved, String> {
    let saved = save_in(&dir()?, id, &name, icon, &params)?;
    crate::tray::presets_changed(&app);
    Ok(saved)
}

#[tauri::command]
pub fn set_wheel(ids: Vec<String>) -> Result<Styles, String> {
    let dir = dir()?;
    let mut styles = Styles::load(&dir)?;
    styles.set_wheel(ids)?;
    styles.save(&dir)?;
    Ok(styles)
}

/// Also moves per-app rules that used the style to the default one.
#[tauri::command]
pub fn delete_style(app: AppHandle, id: String) -> Result<Styles, String> {
    let dir = dir()?;
    let mut styles = Styles::load(&dir)?;
    if styles.remove(&id) {
        let gone = file(&dir, &id);
        let path = profiles::default_path();
        let mut store = ProfileStore::load(&path).map_err(|e| e.to_string())?;
        if forget(&mut store, &gone.to_string_lossy()) {
            store.save(&path).map_err(|e| e.to_string())?;
        }
        styles.save(&dir)?;
        let _ = std::fs::remove_file(gone);
        crate::tray::presets_changed(&app);
    }
    Ok(styles)
}

fn forget(store: &mut ProfileStore, spec: &str) -> bool {
    let mut changed = false;
    for used in store.apps.values_mut().chain([&mut store.fallback]) {
        if used.eq_ignore_ascii_case(spec) {
            *used = profiles::DEFAULT_FALLBACK.into();
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(s: &mut Styles, name: &str, id: &str) -> Result<String, String> {
        s.put(None, name, "star".into(), id.into())
    }

    #[test]
    fn a_saved_style_keeps_every_setting() {
        let root = std::env::temp_dir().join(format!("cast-styles-{}", std::process::id()));
        let dir = root.join("styles");
        let _ = std::fs::remove_dir_all(&root);
        let mut p = ChainParams::preset("gaming").unwrap();
        p.voices.enabled = true;
        p.eq.air_db = 3.5;
        p.idle.after_ms = 4000.0;
        let saved = save_in(&dir, None, " Late night ", "moon".into(), &p).unwrap();
        assert!(is_own(&saved.id));

        let back = Styles::load(&dir).unwrap();
        assert_eq!(back, saved.styles);
        assert_eq!(back.styles[0].name, "Late night");
        let text = std::fs::read_to_string(file(&dir, &saved.id)).unwrap();
        assert_eq!(ChainParams::from_json(&text).unwrap(), p);

        // Saving over a list that can't be read must not wipe it.
        std::fs::write(index(&dir), "{broken").unwrap();
        assert!(save_in(&dir, None, "Other", "star".into(), &p).is_err());
        assert_eq!(std::fs::read_to_string(index(&dir)).unwrap(), "{broken");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn names_are_unique() {
        let mut s = Styles::default();
        put(&mut s, "Late", "style-1").unwrap();
        assert!(put(&mut s, "late", "style-2").is_err());
        assert!(put(&mut s, "Podcast", "style-2").is_err());
        assert!(put(&mut s, "  ", "style-2").is_err());
        assert!(put(&mut s, "a name that is far too long", "style-2").is_err());
        assert_eq!(s.put(Some("style-1".into()), "Late", "moon".into(), String::new()).unwrap(), "style-1");
        assert!(s.put(Some("style-9".into()), "Gone", "moon".into(), String::new()).is_err());
    }

    #[test]
    fn the_wheel_holds_one_to_eight() {
        let mut s = Styles::default();
        for i in 0..7 {
            put(&mut s, &format!("S{i}"), &format!("style-{i}")).unwrap();
        }
        assert_eq!((s.styles.len(), s.wheel.len()), (7, WHEEL_MAX));
        assert!(s.set_wheel(vec![]).is_err());
        assert!(s.set_wheel(vec!["off".into(), "..\\x".into()]).is_err());
        s.set_wheel(vec!["style-1".into(), "style-1".into(), "natural".into()]).unwrap();
        assert_eq!(s.wheel, ["style-1", "natural"]);
        s.set_wheel(vec!["style-1".into()]).unwrap();
        assert!(s.remove("style-1"));
        assert_eq!(s.wheel, ["podcast"]);
        assert!(!s.remove("style-1"));
    }

    #[test]
    fn deleting_moves_app_rules_to_the_default() {
        let mut store = ProfileStore::default();
        store.set_app("Discord.exe", r"C:\x\styles\style-1.json");
        store.set_app("obs64.exe", "streamer");
        assert!(forget(&mut store, r"C:\x\styles\style-1.json"));
        assert_eq!(store.app_rule("Discord.exe").unwrap().1, "podcast");
        assert_eq!(store.app_rule("obs64.exe").unwrap().1, "streamer");
        assert!(!forget(&mut store, r"C:\x\styles\style-1.json"));
    }
}
