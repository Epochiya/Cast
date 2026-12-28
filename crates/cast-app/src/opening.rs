//! The first-launch opening (ui/src/lib/intro.js). It plays once, after the terms are agreed to, and its
//! sound must not go into the mic: while it plays, `terms::check` lets nothing open the mic, be it the
//! window, the tray or a hotkey.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::json;
use tauri::{AppHandle, WebviewWindow};

use crate::{session, terms, tray};

/// In settings.json, next to the terms.
const KEY: &str = "opening_seen";
/// It takes 16 seconds. If the window is closed or hangs meanwhile, the mic is free again after this.
const LONGEST: Duration = Duration::from_secs(30);

static STARTED: Mutex<Option<Instant>> = Mutex::new(None);

fn set(at: Option<Instant>) {
    *STARTED.lock().unwrap_or_else(PoisonError::into_inner) = at;
}

fn holds(started: Option<Instant>, now: Instant) -> bool {
    started.is_some_and(|t| now.duration_since(t) < LONGEST)
}

/// It's on screen, or can still be heard.
pub fn playing() -> bool {
    holds(*STARTED.lock().unwrap_or_else(PoisonError::into_inner), Instant::now())
}

/// Whether to play it now. It counts as seen from here on, so a crash or an early close never brings it
/// back. `again`: asked for in Settings. `full`: takes the whole screen until `end_opening`.
#[tauri::command]
pub fn begin_opening(app: AppHandle, window: WebviewWindow, again: bool, full: bool) -> Result<bool, String> {
    let file = terms::read();
    let mic_open = tray::running_state(&app).0 || session::resuming(&app);
    if !terms::accepted() || mic_open || (!again && file.contains_key(KEY)) {
        return Ok(false);
    }
    terms::save(KEY, json!(true))?;
    set(Some(Instant::now()));
    if full {
        let _ = window.set_fullscreen(true);
    }
    Ok(true)
}

/// The sound is over (or was skipped).
#[tauri::command]
pub fn end_opening(window: WebviewWindow) {
    set(None);
    let _ = window.set_fullscreen(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mic_is_never_held_for_good() {
        let now = Instant::now();
        assert!(!holds(None, now));
        assert!(holds(Some(now), now + Duration::from_secs(16)), "the whole opening and its last notes");
        assert!(!holds(Some(now), now + LONGEST));
    }
}
