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

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{mpsc, Mutex};
use std::time::Duration;

use cast_engine::{find_virtual_output, ChainParams, EngineConfig, EngineKind};
use serde::Serialize;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent, Wry};

use crate::app_settings;
use crate::hotkeys::{self, MuteState};
use crate::host::{self, Cmd, Host};

const TRAY_ID: &str = "cast";
const OVERLAY: &str = "overlay";
const OFF: &str = "off";
/// Generated in CI by `tauri icon` from `icons/source.png` (not committed).
const ICON_PNG: &[u8] = include_bytes!("../icons/32x32.png");

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    pub running: bool,
    pub mute: MuteState,
    /// Raw mic instead of the processed voice. Kept across engine restarts, not across app starts.
    pub bypassed: bool,
    /// Preset id (as `presets` lists it) when the running settings equal one; `None` = custom.
    pub preset: Option<String>,
    /// The running engine's (mic, output) device names.
    pub devices: Option<(String, String)>,
    /// Engine starts so far.
    pub starts: u64,
}

/// What the UI gets with the `app-status` event and the `app_status` command.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatusDto {
    running: bool,
    /// The mic Cast is listening to (or waiting for, while it is unplugged); null when off.
    input: Option<String>,
    muted: bool,
    bypassed: bool,
    preset: Option<String>,
    /// The push-to-talk key, when push-to-talk is on.
    push_to_talk: Option<String>,
}

#[derive(Default)]
pub struct TrayState {
    status: Mutex<Status>,
    /// (mute, bypass) last sent to the running engine (`None` = not sent since it started).
    applied: Mutex<Option<(bool, bool)>>,
    /// What the tray last showed, to skip redundant redraws.
    shown: Mutex<Option<StatusDto>>,
    /// What the UI last started the engine with, for "Cast on" from the tray or a hotkey.
    last_start: Mutex<Option<(EngineConfig, ChainParams)>>,
    /// Times the user turned Cast on or off.
    power_uses: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn dto(app: &AppHandle, s: &Status) -> StatusDto {
    StatusDto {
        running: s.running,
        input: s.devices.as_ref().map(|(input, _)| input.clone()),
        muted: s.mute.muted(),
        bypassed: s.bypassed,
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

/// Changes the status, applies mute and bypass to the engine, tells the UI, and redraws the tray and overlay.
pub fn update(app: &AppHandle, f: impl FnOnce(&mut Status)) {
    let Some(st) = app.try_state::<TrayState>() else { return };
    let (status, before, now) = {
        let mut s = lock(&st.status);
        f(&mut s);
        let now = s.running.then_some((s.mute.muted(), s.bypassed));
        let before = std::mem::replace(&mut *lock(&st.applied), now);
        (s.clone(), before, now)
    };
    if let Some((muted, bypassed)) = now {
        let host = app.state::<Host>();
        if before.map(|b| b.0) != Some(muted) {
            let _ = host.send(Cmd::Mute(muted));
        }
        if before.map(|b| b.1) != Some(bypassed) {
            let _ = host.send(Cmd::Bypass(bypassed));
        }
    }
    let d = dto(app, &status);
    let _ = app.emit("app-status", d.clone());
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || redraw(&handle, &status, &d));
}

/// Engine thread hook: the engine started (or failed: `false`) or stopped. A started engine is
/// neither muted nor bypassed, so both are sent again.
pub fn engine_changed(app: &AppHandle, engine: Option<&cast_engine::Engine>) {
    if let Some(st) = app.try_state::<TrayState>() {
        *lock(&st.applied) = None;
    }
    let devices = engine.map(|e| (e.input_name.clone(), e.output_name.clone()));
    update(app, |s| {
        s.running = devices.is_some();
        s.starts += s.running as u64;
        s.devices = devices;
    });
    crate::auto::engine_changed(app);
}

/// The running engine's (mic, output) device names, or `None` when Cast is off.
pub fn engine_devices(app: &AppHandle) -> Option<(String, String)> {
    app.try_state::<TrayState>().and_then(|st| lock(&st.status).devices.clone())
}

/// Engine thread hook: Cast now listens to another mic (or the same one again); see recover.rs.
pub fn input_reopened(app: &AppHandle, name: &str) {
    update(app, |s| {
        if let Some((input, _)) = &mut s.devices {
            *input = name.to_string();
        }
    });
}

/// Counts engine starts, so a restart on the same devices can be told from no restart.
pub fn engine_starts(app: &AppHandle) -> u64 {
    app.try_state::<TrayState>().map(|st| lock(&st.status).starts).unwrap_or(0)
}

/// Cast was started on "Windows default" rather than on a certain mic.
pub fn follows_default_mic(app: &AppHandle) -> bool {
    let Some(st) = app.try_state::<TrayState>() else { return false };
    let last = lock(&st.last_start);
    last.as_ref().is_some_and(|(config, _)| config.input.is_none())
}

/// Command hook: the UI applied these settings; note which preset they are, if any.
pub fn params_changed(app: &AppHandle, params: &ChainParams) {
    if let Some(st) = app.try_state::<TrayState>() {
        if let Some((_, last)) = lock(&st.last_start).as_mut() {
            *last = *params;
        }
    }
    let presets = host::presets();
    update(app, |s| s.preset = preset_id(&presets, params, s.preset.as_deref()));
}

/// A style was added, changed or deleted: name the current settings again and rebuild the tray menu.
pub fn presets_changed(app: &AppHandle) {
    if let Some(st) = app.try_state::<TrayState>() {
        *lock(&st.shown) = None;
    }
    match last_start(app) {
        Some((_, params)) => params_changed(app, &params),
        None => update(app, |_| {}),
    }
}

/// The same preset, whatever the intensity and other-voices switch: those are the user's own choices
/// on top of any preset.
fn same_preset(a: &ChainParams, b: &ChainParams) -> bool {
    with_choices_of(a, b) == *b
}

/// `preset` with the intensity and other-voices switch of `user`.
fn with_choices_of(preset: &ChainParams, user: &ChainParams) -> ChainParams {
    ChainParams { intensity: user.intensity, voices: user.voices, ..*preset }
}

/// Two styles can have the same settings: then `current` stays, if it is one of them.
fn preset_id(presets: &[host::PresetDto], params: &ChainParams, current: Option<&str>) -> Option<String> {
    let mut same = presets.iter().filter(|p| same_preset(&p.params, params));
    let first = same.next()?;
    let id = if Some(first.id.as_str()) == current { first } else { same.find(|p| Some(p.id.as_str()) == current).unwrap_or(first) };
    Some(id.id.clone())
}

/// The "Off" preset: no processing at all, which is what bypass does.
fn is_off(params: &ChainParams) -> bool {
    ChainParams::preset(OFF).is_some_and(|off| same_preset(&off, params))
}

/// Switches to a preset picked by the tray, a hotkey or auto presets, keeping the user's intensity and
/// other-voices switch; a style of their own brings the ones it was saved with. "Off" sends the raw mic and keeps the settings for later; any other preset
/// ends that.
pub fn use_preset(app: &AppHandle, preset: &ChainParams) {
    if is_off(preset) {
        update(app, |s| s.bypassed = true);
        return;
    }
    let own = host::presets().iter().any(|p| crate::styles::is_own(&p.id) && p.params == *preset);
    let user = last_start(app).map(|(_, params)| params).filter(|_| !own);
    let params = user.map_or(*preset, |u| with_choices_of(preset, &u));
    let _ = app.state::<Host>().send(Cmd::Params(params));
    params_changed(app, &params);
    update(app, |s| s.bypassed = false);
}

/// Exactly these settings again, after an app's style; also while Cast is off, for the next start.
pub fn use_params(app: &AppHandle, params: &ChainParams, bypassed: bool) {
    if running_state(app).0 {
        let _ = app.state::<Host>().send(Cmd::Params(*params));
    }
    params_changed(app, params);
    update(app, |s| s.bypassed = bypassed);
}

/// What Cast was last started with, with the settings as they are now.
pub fn last_start(app: &AppHandle) -> Option<(EngineConfig, ChainParams)> {
    app.try_state::<TrayState>().and_then(|st| lock(&st.last_start).clone())
}

/// `start` command hook: remember the settings so the tray can turn Cast back on the same way.
pub fn starting(app: &AppHandle, config: &EngineConfig, params: &ChainParams) {
    power_used(app);
    restore(app, config, params);
}

/// Take over settings without starting anything (also used at launch, from the last session).
pub fn restore(app: &AppHandle, config: &EngineConfig, params: &ChainParams) {
    if let Some(st) = app.try_state::<TrayState>() {
        *lock(&st.last_start) = Some((config.clone(), *params));
    }
    params_changed(app, params);
}

/// The user turned Cast on or off, so resuming the last session is no longer wanted.
pub fn power_used(app: &AppHandle) {
    if let Some(st) = app.try_state::<TrayState>() {
        st.power_uses.fetch_add(1, Relaxed);
    }
}

pub fn power_uses(app: &AppHandle) -> u64 {
    app.try_state::<TrayState>().map(|st| st.power_uses.load(Relaxed)).unwrap_or(0)
}

/// (running, bypassed)
pub fn running_state(app: &AppHandle) -> (bool, bool) {
    app.try_state::<TrayState>().map(|st| lock(&st.status).clone()).map_or((false, false), |s| (s.running, s.bypassed))
}

pub fn toggle_power(app: &AppHandle) {
    power_used(app);
    if running_state(app).0 {
        let _ = app.state::<Host>().send(Cmd::Stop);
    } else {
        resume(app);
    }
}

/// Starts the engine with what was last used, or defaults if it never started: default mic, the
/// virtual cable, the default engine, the first preset ("My mic" if scanned, else Podcast). Never blocks the caller
/// (often the main thread); a failure arrives as an `engine-error` event.
fn resume(app: &AppHandle) {
    let start = last_start(app).map_or_else(|| default_start(app), Ok);
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = start.and_then(|(config, params)| start_and_wait(&app, config, params)) {
            let _ = app.emit("engine-error", e);
        }
    });
}

/// Starts the engine and waits for the result. Not on the main thread.
pub fn start_and_wait(app: &AppHandle, config: EngineConfig, params: ChainParams) -> Result<(), String> {
    restore(app, &config, &params);
    let (reply, rx) = mpsc::channel();
    app.state::<Host>().send(Cmd::Start { config, params, reply })?;
    rx.recv_timeout(Duration::from_secs(30)).map_err(|_| "the engine did not start in time".to_string())?.map(|_| ())
}

fn default_start(app: &AppHandle) -> Result<(EngineConfig, ChainParams), String> {
    let output = find_virtual_output().ok_or("No virtual cable found. Open Cast to choose an output.")?;
    // A preset picked in the tray before the first start, else the first one.
    let picked = app.try_state::<TrayState>().and_then(|st| lock(&st.status).preset.clone());
    let presets = host::presets();
    let preset = presets.iter().find(|p| Some(&p.id) == picked.as_ref()).or(presets.first());
    let params = preset.map(|p| p.params).unwrap_or_default();
    let config = EngineConfig {
        input: None,
        output: Some(output),
        buffer_ms: 20,
        engine: EngineKind::DEFAULT,
        models: host::models_dir(),
    };
    Ok((config, params))
}

/// The preset to show as current: "Off" while the raw mic goes out.
fn shown_preset(s: &Status) -> Option<&str> {
    if s.bypassed {
        return Some(OFF);
    }
    s.preset.as_deref()
}

/// The next style on the wheel.
pub fn cycle_preset(app: &AppHandle) {
    let mut presets = host::presets();
    let wheel = crate::styles::wheel();
    let place = |p: &host::PresetDto| wheel.iter().position(|id| *id == p.id);
    if presets.iter().any(|p| place(p).is_some()) {
        presets.retain(|p| place(p).is_some());
        presets.sort_by_key(place);
    }
    let Some(st) = app.try_state::<TrayState>() else { return };
    let status = lock(&st.status).clone();
    let current = shown_preset(&status).and_then(|c| presets.iter().position(|p| p.id == c));
    let next = current.map_or(0, |i| (i + 1) % presets.len().max(1));
    if let Some(p) = presets.get(next) {
        select_preset(app, &p.id);
    }
}

fn select_preset(app: &AppHandle, id: &str) {
    if let Some(p) = host::presets().into_iter().find(|p| p.id == id) {
        crate::auto::manual(app);
        if !is_off(&p.params) {
            update(app, |s| s.preset = Some(p.id.clone()));
        }
        use_preset(app, &p.params);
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
    // On another thread, for the same reason as the overlay below.
    static BUILDING: AtomicBool = AtomicBool::new(false);
    if BUILDING.swap(true, Relaxed) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(config) = app.config().app.windows.first() {
            if let Err(e) = WebviewWindowBuilder::from_config(&app, config).and_then(|b| b.build()) {
                eprintln!("main window: {e}");
            }
        }
        BUILDING.store(false, Relaxed);
    });
}

/// `App::run` callback: closing the main window destroys it but keeps Cast (and the engine) running in
/// the tray, and only "Quit" (an explicit exit code) ends the app, unless `close_to_tray` is off.
pub fn on_run_event(app: &AppHandle, event: RunEvent) {
    match event {
        RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        RunEvent::Exit => crate::session::save_now(app),
        RunEvent::WindowEvent { label, event: WindowEvent::CloseRequested { .. }, .. }
            if label == "main" && !app_settings::close_to_tray(app) =>
        {
            app.exit(0);
        }
        _ => {}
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
            let checked = shown_preset(s) == Some(p.id.as_str());
            CheckMenuItem::with_id(app, format!("preset:{}", p.id), p.label, true, checked, None::<&str>)
        })
        .collect::<tauri::Result<_>>()?;
    let refs: Vec<&dyn IsMenuItem<Wry>> = items.iter().map(|i| i as &dyn IsMenuItem<Wry>).collect();
    let presets = Submenu::with_id_and_items(app, "presets", "Style", true, &refs)?;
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
            (true, false) if d.bypassed => (IconKind::On, "Cast: on, bypassed (raw mic)".to_string()),
            (true, false) => (IconKind::On, format!("Cast: on ({})", s.preset.as_deref().unwrap_or("custom"))),
        };
        let _ = tray.set_icon(Some(icon(kind)));
        let _ = tray.set_tooltip(Some(tip));
        if let Ok(menu) = build_menu(app, s) {
            let _ = tray.set_menu(Some(menu));
        }
    }
    show_overlay(app);
}

// ---------- overlay ----------

const OVERLAY_W: f64 = 200.0;
const OVERLAY_H: f64 = 44.0;

fn overlay_wanted(app: &AppHandle) -> bool {
    let Some(st) = app.try_state::<TrayState>() else { return false };
    let s = lock(&st.status);
    s.running && s.mute.muted() && hotkeys::overlay_enabled(app)
}

/// Main thread only. The window is built the first time it's needed, on another thread: this can run
/// inside a click's command, and building a window there locks up the whole app on Windows.
fn show_overlay(app: &AppHandle) {
    static BUILDING: AtomicBool = AtomicBool::new(false);
    let wanted = overlay_wanted(app);
    match app.get_webview_window(OVERLAY) {
        // Still being built: it is shown or hidden when it's ready.
        _ if BUILDING.load(Relaxed) => {}
        Some(w) => {
            let _ = if wanted { w.show() } else { w.hide() };
        }
        None if wanted => {
            BUILDING.store(true, Relaxed);
            let app = app.clone();
            std::thread::spawn(move || {
                let built = build_overlay(&app);
                BUILDING.store(false, Relaxed);
                match built {
                    Ok(_) => {
                        let handle = app.clone();
                        let _ = app.run_on_main_thread(move || show_overlay(&handle));
                    }
                    Err(e) => eprintln!("mute overlay: {e}"),
                }
            });
        }
        None => {}
    }
}

/// Small borderless, transparent, always-on-top, click-through window at the top center of the screen.
fn build_overlay(app: &AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    // Windows that share WebView2's data folder must be opened with the same arguments.
    let args = app.config().app.windows.first().and_then(|w| w.additional_browser_args.clone()).unwrap_or_default();
    let w = WebviewWindowBuilder::new(app, OVERLAY, WebviewUrl::App("overlay.html".into()))
        .additional_browser_args(&args)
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

/// On: the icon as drawn. Muted: its purple turned red. Off: grey, a bit dimmer.
fn recolor(rgba: &mut [u8], kind: IconKind) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let (r, g, b) = (px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0);
        match kind {
            IconKind::On => {}
            IconKind::Muted => {
                if is_purple(r, g, b) {
                    // Swap hue to red, keep brightness: the blue strength moves to the red channel.
                    let hi = b;
                    let lo = g;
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

/// Purple: blue clearly above green, and at least as strong as red.
fn is_purple(r: f32, g: f32, b: f32) -> bool {
    b > 0.2 && b - g > 0.15 && b >= r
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

/// Hear the raw mic instead of Cast's processing, live and without a click. Mute still wins.
#[tauri::command]
pub fn set_bypass(app: AppHandle, on: bool) {
    crate::auto::bypassed(&app, on);
    update(&app, |s| s.bypassed = on);
}

#[cfg(test)]
mod tests {
    use super::*;
    use cast_engine::Intensity;

    const PURPLE: [u8; 4] = [0x97, 0x57, 0xff, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];
    const CLEAR: [u8; 4] = [0, 0, 0, 0];

    fn px(kind: IconKind, p: [u8; 4]) -> [u8; 4] {
        let mut v = p.to_vec();
        recolor(&mut v, kind);
        [v[0], v[1], v[2], v[3]]
    }

    #[test]
    fn muted_icon_turns_purple_red_and_leaves_the_rest() {
        let red = px(IconKind::Muted, PURPLE);
        assert!(red[0] > 180 && red[1] < 90 && red[2] < 90, "{red:?}");
        assert_eq!(red[3], 255);
        assert_eq!(px(IconKind::Muted, WHITE), WHITE);
        assert_eq!(px(IconKind::Muted, CLEAR), CLEAR);
        assert_eq!(px(IconKind::On, PURPLE), PURPLE);
    }

    #[test]
    fn off_icon_is_grey_and_keeps_alpha() {
        let g = px(IconKind::Off, PURPLE);
        assert!(g[0] == g[1] && g[1] == g[2]);
        assert_eq!(g[3], 255);
        assert_eq!(px(IconKind::Off, [10, 200, 180, 77])[3], 77);
    }

    #[test]
    fn purple_detection() {
        assert!(is_purple(0.59, 0.34, 1.0));
        assert!(is_purple(0.79, 0.65, 1.0));
        assert!(!is_purple(1.0, 1.0, 1.0));
        assert!(!is_purple(0.9, 0.2, 0.2));
        assert!(!is_purple(0.05, 0.05, 0.08));
    }

    #[test]
    fn presets_are_recognized_at_any_intensity() {
        let presets = host::presets();
        for p in presets.iter().filter(|p| p.id != "my-mic" && !crate::styles::is_own(&p.id)) {
            for intensity in Intensity::ALL {
                let mut used = ChainParams { intensity, ..p.params };
                used.voices.enabled = true;
                assert!(same_preset(&p.params, &used), "{} at {intensity}", p.id);
                let found = preset_id(&presets, &used, Some(&p.id)).unwrap();
                assert_eq!(found, p.id);
            }
        }
        let mut custom = ChainParams::preset("gaming").unwrap();
        custom.eq.mud_db += 1.0;
        assert_eq!(preset_id(&presets, &custom, Some("gaming")), None);
    }

    #[test]
    fn switching_keeps_intensity_and_voices() {
        let mut user = ChainParams { intensity: Intensity::Broadcast, ..ChainParams::default() };
        user.voices.enabled = true;
        let gaming = ChainParams::preset("gaming").unwrap();
        let out = with_choices_of(&gaming, &user);
        assert_eq!(out.intensity, Intensity::Broadcast);
        assert!(out.voices.enabled);
        assert_eq!(out.denoise, gaming.denoise);
    }

    #[test]
    fn off_means_the_raw_mic() {
        assert!(is_off(&ChainParams::preset("off").unwrap()));
        assert!(is_off(&ChainParams { intensity: Intensity::Subtle, ..ChainParams::preset("off").unwrap() }));
        assert!(!is_off(&ChainParams::default()));
        let s = Status { bypassed: true, preset: Some("gaming".into()), ..Status::default() };
        assert_eq!(shown_preset(&s), Some("off"));
        assert_eq!(shown_preset(&Status { bypassed: false, ..s }), Some("gaming"));
    }
}
