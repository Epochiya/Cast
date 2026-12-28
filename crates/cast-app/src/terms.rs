//! The Terms of Use and Privacy Policy (TERMS.md, PRIVACY.md) have to be agreed to before Cast opens the
//! mic. The window asks; the check is here, so the tray, a hotkey or resuming at launch can't get
//! around it. The version agreed to is kept in `%APPDATA%\Cast\settings.json` as `terms_accepted`.

use serde::Serialize;
use serde_json::{json, Map, Value};
use tauri::AppHandle;

use crate::hotkeys;

/// The "Version" line of both texts. Change all three together when people have to agree again.
pub const VERSION: &str = "2026-12-28.3";
const KEY: &str = "terms_accepted";

#[derive(Serialize)]
pub struct Terms {
    version: &'static str,
    accepted: bool,
    /// Agreed to an older version before.
    updated: bool,
}

pub fn read() -> Map<String, Value> {
    let text = hotkeys::settings_path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

fn agreed(file: &Map<String, Value>) -> Option<&str> {
    file.get(KEY).and_then(Value::as_str)
}

pub fn accepted() -> bool {
    agreed(&read()) == Some(VERSION)
}

/// For everything that opens the mic.
pub fn check() -> Result<(), String> {
    if crate::opening::playing() {
        Err("The opening is still playing. Try again in a moment.".into())
    } else if accepted() {
        Ok(())
    } else {
        Err("Open Cast and agree to the terms first.".into())
    }
}

#[tauri::command]
pub fn get_terms() -> Terms {
    let file = read();
    let old = agreed(&file);
    Terms { version: VERSION, accepted: old == Some(VERSION), updated: old.is_some_and(|v| v != VERSION) }
}

/// `version` is the one that was on screen.
#[tauri::command]
pub fn accept_terms(version: String) -> Result<(), String> {
    if version != VERSION {
        return Err("These aren't the current terms. Restart Cast and try again.".into());
    }
    save(KEY, json!(VERSION))
}

/// Writes one setting and keeps the rest.
pub fn save(key: &str, value: Value) -> Result<(), String> {
    let path = hotkeys::settings_path().ok_or("APPDATA is not set")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut file = read();
    file.insert(key.into(), value);
    let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    app.exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_texts_carry_the_version_people_agree_to() {
        for text in [include_str!("../../../TERMS.md"), include_str!("../../../PRIVACY.md")] {
            assert!(text.contains(&format!("Version {VERSION}")));
        }
    }

    #[test]
    fn only_the_current_version_counts() {
        let file = |v: Value| Map::from_iter([(KEY.to_string(), v)]);
        assert_eq!(agreed(&file(json!(VERSION))), Some(VERSION));
        assert_ne!(agreed(&file(json!("2020-01-01"))), Some(VERSION));
        assert_eq!(agreed(&file(json!(true))), None);
        assert_eq!(agreed(&Map::new()), None);
    }
}
