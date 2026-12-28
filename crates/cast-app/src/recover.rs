//! Keeps Cast going when its microphone disappears: unplugged and plugged back in, a driver restart,
//! or the Windows default changing while Cast is set to "Windows default".
//!
//! Meanwhile Cast Mic plays silence and nothing else stops. [`Recovery`] decides (device-free, unit
//! tested); a background thread feeds it Windows' device events and asks the host to reopen the mic.
//! Events for the UI: `input-gone`, `input-back` (the same mic) and `input-changed` (another mic; also
//! ends "gone"), each `{ name }`. Failed tries are silent and get rarer, up to one every 10 s.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use cast_engine::winaudio::{self, DeviceEvent, DeviceState, DeviceWatcher, Flow, Role};
use serde::Serialize;
use tauri::{App, AppHandle, Emitter, Manager};

use crate::auto::capture_side;
use crate::host::{Cmd, Host};
use crate::tray;

// ---------- the decisions ----------

/// How often retries are considered.
const TICK: Duration = Duration::from_millis(500);
/// Longest wait between tries, in ticks (10 s).
const MAX_WAIT: u32 = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mic {
    /// Windows endpoint id: the same after unplugging and replugging.
    id: String,
    name: String,
}

/// What to tell the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Gone(String),
    Back(String),
    Changed(String),
}

#[derive(Debug)]
pub struct Recovery {
    /// The mic Cast is running on (or was, while it is gone).
    mic: Mic,
    gone: bool,
    /// The mic to open next, if any.
    want: Option<Mic>,
    /// Ticks until the next try, and tries so far.
    wait: u32,
    tries: u32,
}

impl Recovery {
    pub fn new(mic: Mic) -> Self {
        Self { mic, gone: false, want: None, wait: 0, tries: 0 }
    }

    fn open(&mut self, mic: Mic, wait: u32) {
        self.want = Some(mic);
        self.wait = wait;
        self.tries = 0;
    }

    /// A capture device was unplugged, disabled or removed.
    pub fn device_gone(&mut self, id: &str) -> Option<Notice> {
        if self.want.as_ref().is_some_and(|w| w.id == id) {
            self.want = None;
        }
        if id != self.mic.id || self.gone {
            return None;
        }
        self.gone = true;
        Some(Notice::Gone(self.mic.name.clone()))
    }

    /// A capture device became usable.
    pub fn device_active(&mut self, id: &str) {
        // Even if we never saw it go: a quick replug can be over before the first event arrives.
        if id == self.mic.id {
            self.open(self.mic.clone(), 0);
        }
    }

    /// The Windows default mic changed. `follow`: Cast is set to "Windows default". `own`: the
    /// name of Cast's own virtual mic, which it must never listen to.
    pub fn default_changed(&mut self, new: Option<Mic>, follow: bool, own: &str) {
        let Some(new) = new.filter(|n| follow && n.name != own) else { return };
        if new.id != self.mic.id || self.gone {
            self.open(new, 0);
        } else {
            self.want = None; // back to the one already running
        }
    }

    /// The mic stream stopped with an error. If it was unplugged, that event follows; else (format
    /// changed, driver restarted) opening it again fixes it. Wait a tick to tell them apart.
    pub fn stream_failed(&mut self) {
        if !self.gone && self.want.is_none() {
            self.open(self.mic.clone(), 1);
        }
    }

    /// Called every tick: the mic to try opening now, if it's time.
    pub fn due(&mut self) -> Option<Mic> {
        self.want.as_ref()?;
        if self.wait > 0 {
            self.wait -= 1;
            return None;
        }
        self.want.clone()
    }

    /// The result of trying what [`Self::due`] returned.
    pub fn tried(&mut self, ok: bool) -> Option<Notice> {
        if !ok {
            self.tries += 1;
            self.wait = (1 << self.tries.min(5)).min(MAX_WAIT);
            return None;
        }
        let mic = self.want.take()?;
        let was_gone = std::mem::take(&mut self.gone);
        let changed = mic.id != self.mic.id;
        self.mic = mic;
        match (changed, was_gone) {
            (true, _) => Some(Notice::Changed(self.mic.name.clone())),
            (false, true) => Some(Notice::Back(self.mic.name.clone())),
            (false, false) => None,
        }
    }
}

// ---------- runtime ----------

#[derive(Default)]
pub struct RecoverState {
    failed: AtomicBool,
}

#[derive(Debug, Clone, Serialize)]
struct InputDto {
    name: String,
}

pub fn init(app: &mut App) {
    app.manage(RecoverState::default());
    let handle = app.handle().clone();
    let _ = thread::Builder::new().name("cast-mic-recovery".into()).spawn(move || run(handle));
}

/// Engine thread hook: the mic stream stopped with an error.
pub fn stream_failed(app: &AppHandle) {
    if let Some(st) = app.try_state::<RecoverState>() {
        st.failed.store(true, Relaxed);
    }
}

fn run(app: AppHandle) {
    let mut watcher: Option<DeviceWatcher> = None;
    let mut recovery: Option<Recovery> = None;
    // Which engine start `recovery` is about.
    let mut run_id = 0;
    loop {
        let event = match &watcher {
            Some(w) => w.events.recv_timeout(TICK),
            None => {
                thread::sleep(TICK);
                watcher = winaudio::watch_devices().ok();
                Err(RecvTimeoutError::Timeout)
            }
        };
        if matches!(event, Err(RecvTimeoutError::Disconnected)) {
            watcher = None;
        }
        let ticked = event.is_err();

        let Some((input, output)) = tray::engine_devices(&app) else {
            recovery = None;
            continue;
        };
        if recovery.is_none() || run_id != tray::engine_starts(&app) {
            run_id = tray::engine_starts(&app);
            if let Some(st) = app.try_state::<RecoverState>() {
                st.failed.store(false, Relaxed);
            }
            recovery = winaudio::find_capture(Some(&input)).map(|(id, name)| Recovery::new(Mic { id, name }));
        }
        let Some(r) = recovery.as_mut() else { continue };

        let mut notice = None;
        match event {
            Ok(DeviceEvent::StateChanged { id, state: DeviceState::Active, .. }) => r.device_active(&id),
            Ok(DeviceEvent::StateChanged { id, .. } | DeviceEvent::Removed { id, .. }) => notice = r.device_gone(&id),
            Ok(DeviceEvent::DefaultChanged { flow: Flow::Capture, role: Role::Console, id, name }) => {
                let new = id.zip(name).map(|(id, name)| Mic { id, name });
                r.default_changed(new, tray::follows_default_mic(&app), &capture_side(&output));
            }
            // The UI asks for "Hear yourself" again, which then moves to the new device.
            Ok(DeviceEvent::DefaultChanged { flow: Flow::Render, role: Role::Console, .. }) => {
                let _ = app.emit("listening-changed", ());
            }
            _ => {}
        }
        if app.try_state::<RecoverState>().is_some_and(|st| st.failed.swap(false, Relaxed)) {
            r.stream_failed();
        }
        if let Some(n) = notice {
            tell(&app, n);
        }
        if ticked {
            if let Some(mic) = r.due() {
                if let Some(n) = r.tried(reopen(&app, &mic.name)) {
                    tell(&app, n);
                }
            }
        }
    }
}

/// Asks the engine thread to open `name`; true if Cast is listening to it now.
fn reopen(app: &AppHandle, name: &str) -> bool {
    let (reply, rx) = mpsc::channel();
    let sent = app.state::<Host>().send(Cmd::ReopenInput { input: name.to_string(), reply });
    sent.is_ok() && rx.recv_timeout(Duration::from_secs(10)).unwrap_or(false)
}

fn tell(app: &AppHandle, n: Notice) {
    let (event, name) = match n {
        Notice::Gone(name) => ("input-gone", name),
        Notice::Back(name) => ("input-back", name),
        Notice::Changed(name) => ("input-changed", name),
    };
    let _ = app.emit(event, InputDto { name });
}

#[cfg(test)]
mod tests {
    use super::*;

    const CABLE: &str = "CABLE Output (VB-Audio Virtual Cable)";

    fn mic(id: &str) -> Mic {
        Mic { id: id.into(), name: format!("Microphone ({id})") }
    }

    fn on(id: &str) -> Recovery {
        Recovery::new(mic(id))
    }

    #[test]
    fn unplug_and_replug() {
        let mut r = on("fantech");
        assert_eq!(r.device_gone("fantech"), Some(Notice::Gone("Microphone (fantech)".into())));
        assert_eq!(r.device_gone("fantech"), None, "Windows reports it more than once");
        for _ in 0..100 {
            assert_eq!(r.due(), None, "nothing to try while it's gone");
        }
        r.device_active("other");
        assert_eq!(r.due(), None, "another mic is none of our business");
        r.device_active("fantech");
        assert_eq!(r.due(), Some(mic("fantech")));
        assert_eq!(r.tried(true), Some(Notice::Back("Microphone (fantech)".into())));
        assert_eq!(r.due(), None);
    }

    #[test]
    fn a_stream_error_before_the_unplug_event_is_the_same_unplug() {
        let mut r = on("fantech");
        r.stream_failed();
        assert_eq!(r.due(), None, "waits a tick");
        assert!(r.device_gone("fantech").is_some());
        assert_eq!(r.due(), None, "no pointless tries");
        r.stream_failed();
        assert_eq!(r.due(), None);
    }

    #[test]
    fn a_stream_error_alone_reopens_quietly() {
        let mut r = on("fantech");
        r.stream_failed();
        assert_eq!(r.due(), None);
        assert_eq!(r.due(), Some(mic("fantech")));
        assert_eq!(r.tried(true), None, "the mic never left: nothing to tell");
    }

    #[test]
    fn failed_tries_get_rarer_and_stay_silent() {
        let mut r = on("fantech");
        r.device_gone("fantech");
        r.device_active("fantech");
        let mut tries = Vec::new();
        for tick in 0..200 {
            if r.due().is_some() {
                tries.push(tick);
                assert_eq!(r.tried(false), None);
            }
        }
        assert_eq!(&tries[..5], &[0, 3, 8, 17, 34]);
        let last = tries.len() - 1;
        assert_eq!(tries[last] - tries[last - 1], MAX_WAIT + 1, "about every 10 s in the end");
    }

    #[test]
    fn follows_the_windows_default_only_when_asked() {
        let mut r = on("fantech");
        r.default_changed(Some(mic("realtek")), false, CABLE);
        assert_eq!(r.due(), None, "the user picked this mic by name");
        r.default_changed(Some(mic("realtek")), true, CABLE);
        assert_eq!(r.due(), Some(mic("realtek")));
        assert_eq!(r.tried(true), Some(Notice::Changed("Microphone (realtek)".into())));
        // Now the old one can come and go.
        assert_eq!(r.device_gone("fantech"), None);
    }

    #[test]
    fn default_mic_unplugged_moves_on_and_returns() {
        let mut r = on("fantech");
        assert!(r.device_gone("fantech").is_some());
        r.default_changed(Some(mic("realtek")), true, CABLE);
        assert_eq!(r.due(), Some(mic("realtek")));
        assert!(matches!(r.tried(true), Some(Notice::Changed(_))));
        r.device_active("fantech");
        assert_eq!(r.due(), None, "plugged back in, but not the default yet");
        r.default_changed(Some(mic("fantech")), true, CABLE);
        assert_eq!(r.due(), Some(mic("fantech")));
        assert!(matches!(r.tried(true), Some(Notice::Changed(_))));
    }

    #[test]
    fn never_listens_to_cast_mic_or_nothing() {
        let mut r = on("fantech");
        let own = Mic { id: "cable".into(), name: CABLE.into() };
        r.default_changed(Some(own), true, CABLE);
        r.default_changed(None, true, CABLE);
        assert_eq!(r.due(), None);
    }

    #[test]
    fn default_that_flips_back_before_we_act_changes_nothing() {
        let mut r = on("fantech");
        r.default_changed(Some(mic("realtek")), true, CABLE);
        r.default_changed(Some(mic("fantech")), true, CABLE);
        assert_eq!(r.due(), None);
    }

    #[test]
    fn a_target_that_vanishes_is_dropped() {
        let mut r = on("fantech");
        r.default_changed(Some(mic("realtek")), true, CABLE);
        assert_eq!(r.device_gone("realtek"), None);
        assert_eq!(r.due(), None);
    }
}
