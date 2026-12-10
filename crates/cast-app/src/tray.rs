//! Tray icon and menu, the app-wide status (on/off, mute, preset), the "Muted" overlay window, and
//! close-to-tray.
//!
//! [`update`] is the one place status changes: tray clicks, hotkeys, UI commands and the engine
//! thread all go through it. It applies mute to the engine, emits `app-status` to every window, and
//! redraws the tray and overlay on the main thread *without waiting* (a sync command such as `start`
//! blocks the main thread while the engine thread runs this, so waiting there would deadlock).
//!
//! Closing the main window destroys its webview (freeing WebView2's memory, SPEC §1) while the
//! engine keeps running; "Open" builds it again from the config.

use std::sync::{mpsc, Mutex};
use std::time::Duration;

use cast_engine::{find_virtual_output, ChainParams, EngineConfig, EngineKind};
use serde::Serialize;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, Wry};

use crate::hotkeys::{self, MuteState};
use crate::host::{self, Cmd, Host};

const TRAY_ID: &str = "cast";
const OVERLAY: &str = "overlay";
/// Generated in CI by `tauri icon` from `icons/source.png` (not committed).
const ICON_PNG: &[u8] = include_bytes!("../icons/32x32.png");

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    pub running: bool,
    pub mute: MuteState,
    /// Preset id (as `presets` lists it) when the running settings equal one; `None` = custom.
    pub preset: Option<String>,
    /// The running engine's (mic, output) device names.
    pub devices: Option<(String, String)>,
}

/// What the UI gets with the `app-status` event and the `app_status` command.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatusDto {
    running: bool,
    muted: bool,
    preset: Option<String>,
    /// The push-to-talk key, when push-to-talk is on.
    push_to_talk: Option<String>,
}

#[derive(Default)]
pub struct TrayState {
    status: Mutex<Status>,
    /// Mute last sent to the running engine (`None` = not sent since it started).
    applied_mute: Mutex<Option<bool>>,
    /// What the tray last showed, to skip redundant redraws.
    shown: Mutex<Option<StatusDto>>,
    /// What the UI last started the engine with, for "Cast on" from the tray or a hotkey.
    last_start: Mutex<Option<(EngineConfig, ChainParams)>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn dto(app: &AppHandle, s: &Status) -> StatusDto {
    StatusDto {
        running: s.running,
        muted: s.mute.muted(),
        preset: s.preset.clone(),
        push_to_talk: if s.mute.ptt_enabled { hotkeys::push_to_talk_key(app) } else { None },
    }
}

/// Builds the tray. Call first in `setup`.
pub fn init(app: &mut App) -> tauri::Result<()> {
    app.manage(TrayState::default());
    let handle = app.handle().clone();
    let menu = build_menu(&handle, &Status::default())?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon(IconKind::Off))
        .tooltip("Cast: off")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(on_menu)
        .on_tray_icon_event(|tray: &TrayIcon, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                open_main(tray.app_handle());
            }
        })
        .build(app.handle())?;
    Ok(())
}

/// Changes the status, applies mute to the engine, tells the UI, and redraws the tray and overlay.
pub fn update(app: &AppHandle, f: impl FnOnce(&mut Status)) {
    let Some(st) = app.try_state::<TrayState>() else { return };
    let (status, send_mute) = {
        let mut s = lock(&st.status);
        f(&mut s);
        let muted = s.mute.muted();
        let mut applied = lock(&st.applied_mute);
        let send = if s.running && *applied != Some(muted) {
            *applied = Some(muted);
            Some(muted)
        } else {
            None
        };
        if !s.running {
            *applied = None;
        }
        (s.clone(), send)
    };
    if let Some(m) = send_mute {
        let _ = app.state::<Host>().send(Cmd::Mute(m));
    }
    let d = dto(app, &status);
    let _ = app.emit("app-status", d.clone());
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || redraw(&handle, &status, &d));
}

/// Engine thread hook: the engine started (or failed: `false`) or stopped. A started engine is
/// unmuted, so the current mute is sent again.
pub fn engine_changed(app: &AppHandle, engine: Option<&cast_engine::Engine>) {
    if let Some(st) = app.try_state::<TrayState>() {
        *lock(&st.applied_mute) = None;
    }
    let devices = engine.map(|e| (e.input_name.clone(), e.output_name.clone()));
    update(app, |s| {
        s.running = devices.is_some();
        s.devices = devices;
    });
    crate::auto::engine_changed(app);
}

/// The running engine's (mic, output) device names, or `None` when Cast is off.
pub fn engine_devices(app: &AppHandle) -> Option<(String, String)> {
    app.try_state::<TrayState>().and_then(|st| lock(&st.status).devices.clone())
}

/// Command hook: the UI applied these settings; note which preset they are, if any.
pub fn params_changed(app: &AppHandle, params: &ChainParams) {
    if let Some(st) = app.try_state::<TrayState>() {
        if let Some((_, last)) = lock(&st.last_start).as_mut() {
            *last = *params;
        }
    }
    let id = host::presets().into_iter().find(|p| p.params == *params).map(|p| p.id);
    update(app, |s| s.preset = id);
}

/// `start` command hook: remember the settings so the tray can turn Cast back on the same way.
pub fn starting(app: &AppHandle, config: &EngineConfig, params: &ChainParams) {
    if let Some(st) = app.try_state::<TrayState>() {
        *lock(&st.last_start) = Some((config.clone(), *params));
    }
    params_changed(app, params);
}

pub fn toggle_power(app: &AppHandle) {
    let running = app.try_state::<TrayState>().map(|st| lock(&st.status).running).unwrap_or(false);
    if running {
        let _ = app.state::<Host>().send(Cmd::Stop);
    } else {
        resume(app);
    }
}

/// Starts the engine with what the UI last used, or defaults if it never started: default mic, the
/// virtual cable, dfn3, the first preset ("My mic" if scanned, else Podcast). Never blocks the caller
/// (often the main thread); a failure arrives as an `engine-error` event.
fn resume(app: &AppHandle) {
    let last = app.try_state::<TrayState>().and_then(|st| lock(&st.last_start).clone());
    let start = match last {
        Some(l) => Ok(l),
        None => default_start(),
    };
    let (config, params) = match start {
        Ok(s) => s,
        Err(e) => {
            let _ = app.emit("engine-error", e);
            return;
        }
    };
    params_changed(app, &params);
    let (reply, rx) = mpsc::channel();
    if let Err(e) = app.state::<Host>().send(Cmd::Start { config, params, reply }) {
        let _ = app.emit("engine-error", e);
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => {
            let _ = app.emit("engine-error", e);
        }
        Err(_) => {
            let _ = app.emit("engine-error", "the engine did not start in time".to_string());
        }
    });
}

fn default_start() -> Result<(EngineConfig, ChainParams), String> {
    let output = find_virtual_output().ok_or("No virtual cable found. Open Cast to choose an output.")?;
    let params = host::presets().into_iter().next().map(|p| p.params).unwrap_or_default();
    let config = EngineConfig {
        input: None,
        output: Some(output),
        buffer_ms: 20,
        engine: EngineKind::DeepFilter,
        models: host::models_dir(),
    };
    Ok((config, params))
}

pub fn cycle_preset(app: &AppHandle) {
    let presets = host::presets();
    if presets.is_empty() {
        return;
    }
    let current = app.try_state::<TrayState>().and_then(|st| lock(&st.status).preset.clone());
    let next = match current.and_then(|c| presets.iter().position(|p| p.id == c)) {
        Some(i) => (i + 1) % presets.len(),
        None => 0,
    };
    select_preset(app, &presets[next].id);
}

fn select_preset(app: &AppHandle, id: &str) {
    if let Some(p) = host::presets().into_iter().find(|p| p.id == id) {
        crate::auto::manual(app);
        let _ = app.state::<Host>().send(Cmd::Params(p.params));
        update(app, |s| s.preset = Some(p.id));
    }
}

/// Shows the main window, or builds it again if closing destroyed it.
pub fn open_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    if let Some(config) = app.config().app.windows.first() {
        if let Ok(builder) = WebviewWindowBuilder::from_config(app, config) {
            let _ = builder.build();
        }
    }
}

/// `App::run` callback: closing the last window destroys it but keeps Cast (and the engine) running in
/// the tray. Only "Quit" (an explicit exit code) ends the app.
pub fn on_run_event(_app: &AppHandle, event: RunEvent) {
    if let RunEvent::ExitRequested { code: None, api, .. } = event {
        api.prevent_exit();
    }
}

fn on_menu(app: &AppHandle, event: MenuEvent) {
    match event.id().as_ref() {
        "power" => toggle_power(app),
        "mute" => update(app, |s| s.mute.toggle()),
        "open" => open_main(app),
        "quit" => app.exit(0),
        id => {
            if let Some(preset) = id.strip_prefix("preset:") {
                select_preset(app, preset);
            }
        }
    }
}

fn build_menu(app: &AppHandle, s: &Status) -> tauri::Result<Menu<Wry>> {
    let power = CheckMenuItem::with_id(app, "power", "Cast on", true, s.running, None::<&str>)?;
    let mute = CheckMenuItem::with_id(app, "mute", "Mute", true, s.mute.muted(), None::<&str>)?;
    let items: Vec<CheckMenuItem<Wry>> = host::presets()
        .into_iter()
        .map(|p| {
            let checked = s.preset.as_deref() == Some(p.id.as_str());
            CheckMenuItem::with_id(app, format!("preset:{}", p.id), p.label, true, checked, None::<&str>)
        })
        .collect::<tauri::Result<_>>()?;
    let refs: Vec<&dyn IsMenuItem<Wry>> = items.iter().map(|i| i as &dyn IsMenuItem<Wry>).collect();
    let presets = Submenu::with_id_and_items(app, "presets", "Preset", true, &refs)?;
    let open = MenuItem::with_id(app, "open", "Open Cast", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    Menu::with_items(app, &[&power, &mute, &presets, &sep, &open, &quit])
}

/// Main thread only.
fn redraw(app: &AppHandle, s: &Status, d: &StatusDto) {
    let Some(st) = app.try_state::<TrayState>() else { return };
    {
        let mut shown = lock(&st.shown);
        if shown.as_ref() == Some(d) {
            return;
        }
        *shown = Some(d.clone());
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let (kind, tip) = match (s.running, d.muted) {
            (false, _) => (IconKind::Off, "Cast: off".to_string()),
            (true, true) => (IconKind::Muted, "Cast: muted".to_string()),
            (true, false) => (IconKind::On, format!("Cast: on ({})", s.preset.as_deref().unwrap_or("custom"))),
        };
        let _ = tray.set_icon(Some(icon(kind)));
        let _ = tray.set_tooltip(Some(tip));
        if let Ok(menu) = build_menu(app, s) {
            let _ = tray.set_menu(Some(menu));
        }
    }
    show_overlay(app, s.running && d.muted && hotkeys::overlay_enabled(app));
}

// ---------- overlay ----------

const OVERLAY_W: f64 = 200.0;
const OVERLAY_H: f64 = 44.0;

fn show_overlay(app: &AppHandle, show: bool) {
    let existing = app.get_webview_window(OVERLAY);
    if !show {
        if let Some(w) = existing {
            let _ = w.hide();
        }
        return;
    }
    let w = match existing {
        Some(w) => w,
        None => match build_overlay(app) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("mute overlay: {e}");
                return;
            }
        },
    };
    let _ = w.show();
}

/// Small borderless, transparent, always-on-top, click-through window at the top center of the screen.
fn build_overlay(app: &AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    let w = WebviewWindowBuilder::new(app, OVERLAY, WebviewUrl::App("overlay.html".into()))
        .title("Cast: muted")
        .inner_size(OVERLAY_W, OVERLAY_H)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        .build()?;
    if let Ok(Some(m)) = w.primary_monitor() {
        let scale = m.scale_factor();
        let width = m.size().width as f64 / scale;
        let _ = w.set_position(tauri::LogicalPosition::new((width - OVERLAY_W) / 2.0, 24.0));
    }
    w.set_ignore_cursor_events(true)?;
    Ok(w)
}

// ---------- icons ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum IconKind {
    On,
    Muted,
    Off,
}

fn icon(kind: IconKind) -> Image<'static> {
    match Image::from_bytes(ICON_PNG) {
        Ok(img) => {
            let mut rgba = img.rgba().to_vec();
            recolor(&mut rgba, kind);
            Image::new_owned(rgba, img.width(), img.height())
        }
        Err(_) => Image::new_owned(vec![0, 0, 0, 0], 1, 1),
    }
}

/// On: the icon as drawn. Muted: its teal turned red. Off: grey, a bit dimmer.
fn recolor(rgba: &mut [u8], kind: IconKind) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let (r, g, b) = (px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0);
        match kind {
            IconKind::On => {}
            IconKind::Muted => {
                if is_teal(r, g, b) {
                    // Swap hue to red, keep brightness: teal's strength moves to the red channel.
                    let hi = g.max(b);
                    let lo = r;
                    px[0] = (hi * 255.0) as u8;
                    px[1] = (lo * 0.9 * 255.0) as u8;
                    px[2] = (lo * 0.9 * 255.0) as u8;
                }
            }
            IconKind::Off => {
                let luma = 0.299 * r + 0.587 * g + 0.114 * b;
                let v = (luma * 0.85 * 255.0) as u8;
                px[0] = v;
                px[1] = v;
                px[2] = v;
            }
        }
    }
}

/// Teal/cyan: green and blue clearly above red.
fn is_teal(r: f32, g: f32, b: f32) -> bool {
    let hi = g.max(b);
    hi > 0.2 && hi - r > 0.15 && (g - b).abs() < 0.45
}

// ---------- commands ----------

#[tauri::command]
pub fn app_status(app: AppHandle) -> StatusDto {
    let s = app.try_state::<TrayState>().map(|st| lock(&st.status).clone()).unwrap_or_default();
    dto(&app, &s)
}

/// Latched mute from the UI (push-to-talk still applies on top).
#[tauri::command]
pub fn set_muted(app: AppHandle, muted: bool) {
    update(&app, |s| s.mute.latched = muted);
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEAL: [u8; 4] = [0x2d, 0xd4, 0xbf, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];
    const CLEAR: [u8; 4] = [0, 0, 0, 0];

    fn px(kind: IconKind, p: [u8; 4]) -> [u8; 4] {
        let mut v = p.to_vec();
        recolor(&mut v, kind);
        [v[0], v[1], v[2], v[3]]
    }

    #[test]
    fn muted_icon_turns_teal_red_and_leaves_the_rest() {
        let red = px(IconKind::Muted, TEAL);
        assert!(red[0] > 180 && red[1] < 70 && red[2] < 70, "{red:?}");
        assert_eq!(red[3], 255);
        assert_eq!(px(IconKind::Muted, WHITE), WHITE);
        assert_eq!(px(IconKind::Muted, CLEAR), CLEAR);
        assert_eq!(px(IconKind::On, TEAL), TEAL);
    }

    #[test]
    fn off_icon_is_grey_and_keeps_alpha() {
        let g = px(IconKind::Off, TEAL);
        assert!(g[0] == g[1] && g[1] == g[2]);
        assert_eq!(g[3], 255);
        assert_eq!(px(IconKind::Off, [10, 200, 180, 77])[3], 77);
    }

    #[test]
    fn teal_detection() {
        assert!(is_teal(0.18, 0.83, 0.75));
        assert!(!is_teal(1.0, 1.0, 1.0));
        assert!(!is_teal(0.9, 0.2, 0.2));
        assert!(!is_teal(0.05, 0.05, 0.08));
    }
}
