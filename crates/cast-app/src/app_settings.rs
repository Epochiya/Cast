//! App settings that aren't about sound: start with Windows, turn on at launch, and what closing the
//! window does.
//!
//! Kept in `%APPDATA%\Cast\settings.json` next to the hotkeys; only this module's keys are touched.
//! Start with Windows is the per-user Run key (no admin rights), which is also what is read back: if
//! the user removes or disables Cast in Task Manager, the switch in Cast shows it.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use serde::Serialize;
use serde_json::{json, Map, Value};
use tauri::{App, AppHandle, Manager};

use crate::hotkeys;

/// Passed by the Run key: start in the tray, without a window.
pub const HIDDEN_ARG: &str = "--hidden";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AppSettings {
    start_with_windows: bool,
    /// Closing the window keeps Cast running in the tray; off = closing it quits.
    close_to_tray: bool,
    /// Turn Cast on at launch if it was on at the last quit (session.rs).
    resume_on_launch: bool,
}

pub struct AppSettingsState {
    close_to_tray: AtomicBool,
    resume_on_launch: AtomicBool,
}

/// Started by Windows rather than by the user.
pub fn started_hidden() -> bool {
    std::env::args().any(|a| a == HIDDEN_ARG)
}

pub fn init(app: &mut App) {
    let file = read_file();
    app.manage(AppSettingsState {
        close_to_tray: AtomicBool::new(on_unless_off(&file, "close_to_tray")),
        resume_on_launch: AtomicBool::new(on_unless_off(&file, "resume_on_launch")),
    });
    autostart::repair();
}

pub fn close_to_tray(app: &AppHandle) -> bool {
    app.try_state::<AppSettingsState>().is_none_or(|s| s.close_to_tray.load(Relaxed))
}

pub fn resume_on_launch(app: &AppHandle) -> bool {
    app.try_state::<AppSettingsState>().is_none_or(|s| s.resume_on_launch.load(Relaxed))
}

// ---------- settings.json ----------

fn read_file() -> Map<String, Value> {
    let text = hotkeys::settings_path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    parse(&text)
}

/// Missing or broken file = no settings.
fn parse(text: &str) -> Map<String, Value> {
    match serde_json::from_str(text) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// Settings that are on unless turned off.
fn on_unless_off(file: &Map<String, Value>, key: &str) -> bool {
    file.get(key).and_then(Value::as_bool).unwrap_or(true)
}

/// Sets this module's keys and keeps every other one.
fn merged(mut file: Map<String, Value>, s: AppSettings) -> Map<String, Value> {
    file.insert("start_with_windows".into(), json!(s.start_with_windows));
    file.insert("close_to_tray".into(), json!(s.close_to_tray));
    file.insert("resume_on_launch".into(), json!(s.resume_on_launch));
    file
}

fn save(s: AppSettings) -> Result<(), String> {
    let path = hotkeys::settings_path().ok_or("APPDATA is not set")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(&merged(read_file(), s)).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

// ---------- commands ----------

#[tauri::command]
pub fn get_app_settings(app: AppHandle) -> AppSettings {
    AppSettings {
        start_with_windows: autostart::enabled(),
        close_to_tray: close_to_tray(&app),
        resume_on_launch: resume_on_launch(&app),
    }
}

/// A setting that is left out keeps its value. Returns all of them as they are now.
#[tauri::command(rename_all = "snake_case")]
pub fn set_app_settings(
    app: AppHandle,
    start_with_windows: Option<bool>,
    close_to_tray: Option<bool>,
    resume_on_launch: Option<bool>,
) -> Result<AppSettings, String> {
    if let Some(on) = start_with_windows {
        autostart::set(on)?;
    }
    if let Some(on) = close_to_tray {
        app.state::<AppSettingsState>().close_to_tray.store(on, Relaxed);
    }
    if let Some(on) = resume_on_launch {
        app.state::<AppSettingsState>().resume_on_launch.store(on, Relaxed);
    }
    let now = get_app_settings(app);
    save(now)?;
    Ok(now)
}

// ---------- start with Windows ----------

/// What the Run key holds for a program: its quoted path, and to start hidden.
fn run_command(exe: &Path) -> String {
    format!("\"{}\" {HIDDEN_ARG}", exe.display())
}

/// The program a Run entry of ours starts.
fn program_in(command: &str) -> Option<&str> {
    command.strip_prefix('"')?.split('"').next()
}

/// Task Manager's on/off for a Run entry (`StartupApproved`): an odd first byte means off.
fn switched_off(approved: &[u8]) -> bool {
    approved.first().is_some_and(|b| b & 1 == 1)
}

mod autostart {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
    use windows::Win32::System::Registry::{
        RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
    };

    use super::{program_in, run_command, switched_off};

    const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const APPROVED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
    const NAME: &str = "Cast";

    pub fn enabled() -> bool {
        read_text(RUN, NAME).is_some() && !read_bytes(APPROVED, NAME).is_some_and(|b| switched_off(&b))
    }

    pub fn set(on: bool) -> Result<(), String> {
        if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            write_text(RUN, NAME, &run_command(&exe))?;
            // Turned off in Task Manager earlier: the user just turned it on again here.
            delete(APPROVED, NAME)
        } else {
            delete(RUN, NAME)
        }
    }

    /// Cast was moved: point the entry at this copy. One that still works is left alone, so trying out
    /// another copy doesn't take over.
    pub fn repair() {
        let Some(command) = read_text(RUN, NAME) else { return };
        if program_in(&command).is_some_and(|p| std::path::Path::new(p).exists()) {
            return;
        }
        if let Ok(exe) = std::env::current_exe() {
            let _ = write_text(RUN, NAME, &run_command(&exe));
        }
    }

    fn check(what: &str, r: WIN32_ERROR) -> Result<(), String> {
        if r == ERROR_SUCCESS {
            return Ok(());
        }
        Err(format!("Windows didn't let Cast {what} its startup entry (error {})", r.0))
    }

    pub(super) fn write_text(key: &str, name: &str, text: &str) -> Result<(), String> {
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let bytes = (wide.len() * 2) as u32;
        let data = Some(wide.as_ptr().cast());
        let r = unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), REG_SZ.0, data, bytes)
        };
        check("write", r)
    }

    /// Already gone counts as deleted.
    pub(super) fn delete(key: &str, name: &str) -> Result<(), String> {
        let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name)) };
        if r == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        check("remove", r)
    }

    pub(super) fn read_text(key: &str, name: &str) -> Option<String> {
        let mut buf = [0u16; 2048];
        let mut bytes = (buf.len() * 2) as u32;
        let (key, name) = (HSTRING::from(key), HSTRING::from(name));
        let data = Some(buf.as_mut_ptr().cast());
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, &name, RRF_RT_REG_SZ, None, data, Some(&mut bytes)) };
        (r == ERROR_SUCCESS).then(|| unsafe { PCWSTR(buf.as_ptr()).to_string() }.ok())?
    }

    fn read_bytes(key: &str, name: &str) -> Option<Vec<u8>> {
        let mut buf = [0u8; 64];
        let mut bytes = buf.len() as u32;
        let (key, name) = (HSTRING::from(key), HSTRING::from(name));
        let data = Some(buf.as_mut_ptr().cast());
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, &name, RRF_RT_REG_BINARY, None, data, Some(&mut bytes)) };
        (r == ERROR_SUCCESS).then(|| buf[..bytes as usize].to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_to_tray_is_on_unless_turned_off() {
        assert!(on_unless_off(&parse(""), "close_to_tray"));
        assert!(on_unless_off(&parse("{}"), "close_to_tray"));
        assert!(on_unless_off(&parse("not json"), "close_to_tray"));
        assert!(!on_unless_off(&parse(r#"{"close_to_tray":false}"#), "close_to_tray"));
    }

    #[test]
    fn saving_keeps_the_other_settings() {
        let file = parse(r#"{"hotkeys":{"toggle_mute":"F9"},"auto_presets":true,"close_to_tray":true}"#);
        let out = merged(file, AppSettings { start_with_windows: true, close_to_tray: false, resume_on_launch: true });
        assert_eq!(out["hotkeys"]["toggle_mute"], "F9");
        assert_eq!(out["auto_presets"], true);
        assert_eq!(out["start_with_windows"], true);
        assert!(!on_unless_off(&out, "close_to_tray"));
        // And the hotkeys module keeps ours.
        let text = Value::Object(out).to_string();
        let back = parse(&hotkeys::Settings::from_json(&text).unwrap().to_json());
        assert_eq!(back["start_with_windows"], true);
        assert_eq!(back["close_to_tray"], false);
    }

    #[test]
    fn run_entry_is_quoted_and_starts_hidden() {
        let c = run_command(Path::new("C:\\Program Files\\Cast\\CastApp.exe"));
        assert_eq!(c, "\"C:\\Program Files\\Cast\\CastApp.exe\" --hidden");
        assert_eq!(program_in(&c), Some("C:\\Program Files\\Cast\\CastApp.exe"));
        assert_eq!(program_in("C:\\x.exe"), None);
    }

    #[test]
    fn task_manager_switch() {
        assert!(!switched_off(&[]));
        assert!(!switched_off(&[2, 0, 0, 0]));
        assert!(switched_off(&[3, 0, 0, 0, 1, 2, 3, 4]));
    }

    #[test]
    fn registry_round_trip() {
        // A key of our own, not the real Run key: a test must never change what starts with Windows.
        let key = format!("Software\\CastTest-{}", std::process::id());
        assert_eq!(autostart::read_text(&key, "Cast"), None);
        autostart::write_text(&key, "Cast", "\"C:\\a b\\Cast.exe\" --hidden").unwrap();
        assert_eq!(autostart::read_text(&key, "Cast").as_deref(), Some("\"C:\\a b\\Cast.exe\" --hidden"));
        autostart::delete(&key, "Cast").unwrap();
        assert_eq!(autostart::read_text(&key, "Cast"), None);
        autostart::delete(&key, "Cast").unwrap();
    }
}
