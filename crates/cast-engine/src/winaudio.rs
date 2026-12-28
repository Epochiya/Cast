//! Windows audio-endpoint facts the engine itself doesn't need, read through Core Audio (MMDevice) COM:
//!
//! 1. [`enhancements`]: are Windows "audio enhancements" (system effects / APOs) on for a mic? They fight
//!    Cast's own processing, so Mic Scan turns `On` into a tip.
//! 2. [`apps_using`]: which processes have an audio session on a capture endpoint, e.g. Discord.exe on
//!    "CABLE Output" (the other end of Cast Mic). Basis for per-app presets.
//! 3. [`watch_devices`]: device added / removed / state / default changes from a background thread, for
//!    per-mic profiles.
//!
//! Every call runs on its own short-lived thread with COM initialized (MTA), so callers don't need COM and
//! a caller's apartment (e.g. a UI thread in STA) doesn't matter. None of this is real-time safe: never
//! call it from an audio callback. Missing devices, properties or permissions read as "unknown" / empty,
//! never as errors.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use crate::devices::match_name;
use windows::core::{implement, Interface, HSTRING, PCWSTR, PROPVARIANT, PWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, AudioSessionStateActive, AudioSessionStateExpired,
    EDataFlow, ERole, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, IMMEndpoint,
    IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, DEVICE_STATE, DEVICE_STATE_ACTIVE,
};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_ANY, RRF_RT_REG_DWORD};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PROPERTYKEY};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowLongW, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, GWL_EXSTYLE,
    GW_OWNER, WS_EX_TOOLWINDOW,
};

use crate::Result;

// ---------------------------------------------------------------------------------------------------------
// Public types

/// Windows audio enhancements (system effects) on one capture endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enhancements {
    /// Enhancements are enabled and the driver registers effect APOs: Windows processes the mic before Cast.
    On,
    /// The user turned enhancements off ("Audio enhancements: Off" / "Disable all enhancements").
    Off,
    /// Enhancements aren't disabled, but the endpoint registers no effect APOs, so there's nothing to fight.
    NoEffects,
    /// Couldn't read either the setting or the effects (missing device, property or permission).
    Unknown,
}

impl std::fmt::Display for Enhancements {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Enhancements::On => "on",
            Enhancements::Off => "off",
            Enhancements::NoEffects => "no effects installed",
            Enhancements::Unknown => "unknown",
        })
    }
}

/// A process with an audio session on an endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSession {
    pub pid: u32,
    /// Executable file name, e.g. "Discord.exe". `None` if the process can't be opened (protected / gone).
    pub exe: Option<String>,
    /// Streaming right now. Inactive sessions are apps that opened the device and are paused or idle.
    pub active: bool,
}

/// An app recording from a microphone right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicApp {
    pub pid: u32,
    /// Executable file name, e.g. "Discord.exe".
    pub exe: String,
    /// The program's own name ("Discord"), or the exe name without ".exe" if it has none.
    pub name: String,
    /// Friendly name of the microphone it records from.
    pub mic: String,
}

/// A program with a window open, as in the taskbar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenApp {
    pub pid: u32,
    /// Executable file name, e.g. "Discord.exe".
    pub exe: String,
    /// The program's own name ("Discord"), or the exe name without ".exe" if it has none.
    pub name: String,
}

/// A capture endpoint with everything this module knows about it.
#[derive(Debug, Clone)]
pub struct CaptureDetails {
    /// Endpoint id, e.g. "{0.0.1.00000000}.{guid}". Stable across reboots; use it as a per-mic profile key.
    pub id: String,
    /// Friendly name, the same string cpal (and `cast list`) shows.
    pub name: String,
    /// Windows default mic (console role).
    pub is_default: bool,
    /// Default communications mic (what Discord/Teams pick on "Default").
    pub is_default_comms: bool,
    pub enhancements: Enhancements,
    pub apps: Vec<AppSession>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Render,
    Capture,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Console,
    Multimedia,
    Communications,
}

/// Endpoint state, from `DEVICE_STATE_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceState {
    Active,
    Disabled,
    NotPresent,
    Unplugged,
    Other(u32),
}

/// A device change. `name` and `flow` are looked up when the event arrives; they are `None` if the
/// device is already gone and wasn't seen before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceEvent {
    Added { id: String, name: Option<String>, flow: Option<Flow> },
    Removed { id: String, name: Option<String>, flow: Option<Flow> },
    /// The usual signal for plugging / unplugging a USB or jack mic (Added/Removed are rare).
    StateChanged { id: String, name: Option<String>, flow: Option<Flow>, state: DeviceState },
    /// `id` is `None` when there is no default device left for this flow and role.
    DefaultChanged { flow: Flow, role: Role, id: Option<String>, name: Option<String> },
}

// ---------------------------------------------------------------------------------------------------------
// Public functions

/// Every active capture endpoint with its enhancements state and the apps using it. Empty if there are
/// no devices or Core Audio isn't reachable.
pub fn capture_details() -> Vec<CaptureDetails> {
    on_com_thread(|| {
        let Some(en) = enumerator() else { return Vec::new() };
        let default = default_id(&en, eConsole);
        let comms = default_id(&en, eCommunications);
        active_endpoints(&en, eCapture)
            .into_iter()
            .map(|(id, name, dev)| CaptureDetails {
                is_default: default.as_deref() == Some(&id),
                is_default_comms: comms.as_deref() == Some(&id),
                enhancements: read_enhancements(&dev, &id),
                apps: sessions(&dev),
                id,
                name,
            })
            .collect()
    })
}

/// Enhancements state of the first active capture endpoint whose name contains `query` (any case), or of
/// the default mic when `query` is `None`. `Unknown` if there's no such device.
pub fn enhancements(query: Option<&str>) -> Enhancements {
    with_capture_device(query, read_enhancements).unwrap_or(Enhancements::Unknown)
}

/// Processes with a live (not expired) audio session on the first active capture endpoint whose name
/// contains `query` (any case), e.g. "CABLE Output". Empty if there's no such device.
pub fn apps_using(query: &str) -> Vec<AppSession> {
    with_capture_device(Some(query), |dev, _| sessions(dev)).unwrap_or_default()
}

/// Every app recording from any microphone right now, one entry per app and mic. Empty if there are
/// none or Core Audio isn't reachable.
pub fn mic_apps() -> Vec<MicApp> {
    on_com_thread(|| {
        let Some(en) = enumerator() else { return Vec::new() };
        let mut out = Vec::new();
        for (_, mic, dev) in active_endpoints(&en, eCapture) {
            for s in sessions(&dev).into_iter().filter(|s| s.active) {
                let Some(exe) = s.exe else { continue };
                let name = program_name(&process_path(s.pid).unwrap_or_default(), &exe);
                out.push(MicApp { pid: s.pid, exe, name, mic: mic.clone() });
            }
        }
        out
    })
}

/// Parts of Windows itself that own windows: never an app someone talks in.
const WINDOWS_ITSELF: [&str; 8] = [
    "explorer.exe",
    "applicationframehost.exe",
    "textinputhost.exe",
    "systemsettings.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "lockapp.exe",
];

/// The programs with a window open now, one entry per program. Reads only which program owns each
/// window, not the window's title or content.
pub fn open_apps() -> Vec<OpenApp> {
    unsafe extern "system" fn each(window: HWND, pids: LPARAM) -> BOOL {
        let pids = &mut *(pids.0 as *mut Vec<u32>);
        let mut cloaked = 0u32; // on, but not on screen: suspended Store apps
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
        let tool = GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
        let owned = GetWindow(window, GW_OWNER).0 != 0;
        if IsWindowVisible(window).as_bool() && cloaked == 0 && !tool && !owned && GetWindowTextLengthW(window) > 0 {
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            if !pids.contains(&pid) {
                pids.push(pid);
            }
        }
        BOOL::from(true)
    }
    let mut pids: Vec<u32> = Vec::new();
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut pids as *mut Vec<u32> as isize)) };
    let mut out: Vec<OpenApp> = Vec::new();
    for pid in pids {
        let Some(path) = process_path(pid) else { continue };
        let exe = path.rsplit('\\').next().unwrap_or(&path).to_string();
        let known = out.iter().any(|a| a.exe.eq_ignore_ascii_case(&exe));
        if !known && !WINDOWS_ITSELF.iter().any(|w| w.eq_ignore_ascii_case(&exe)) {
            out.push(OpenApp { pid, name: program_name(&path, &exe), exe });
        }
    }
    out
}

/// What to call a program: its own description, else its file name.
fn program_name(path: &str, exe: &str) -> String {
    file_description(path)
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| exe.strip_suffix(".exe").unwrap_or(exe).to_string())
}

/// (endpoint id, friendly name) of the first active capture endpoint whose name contains `query` (any
/// case), or of the default mic when `query` is `None`. The id is the key for per-mic profiles.
pub fn find_capture(query: Option<&str>) -> Option<(String, String)> {
    with_capture_device(query, |dev, id| (id.to_string(), device_name(dev).unwrap_or_else(|| "<unnamed>".into())))
}

/// Starts a background thread that reports device changes (both flows; filter on `flow` for mics).
/// Events stop when the [`DeviceWatcher`] is dropped. Fails only if Core Audio can't be reached.
pub fn watch_devices() -> Result<DeviceWatcher> {
    let (tx, events) = mpsc::channel();
    let (raw_tx, raw_rx) = mpsc::channel::<Raw>();
    let (ready_tx, ready_rx) = mpsc::channel::<std::result::Result<(), String>>();
    let stop = raw_tx.clone();
    let thread = thread::Builder::new()
        .name("cast-device-watch".into())
        .spawn(move || {
            let _com = Com::init();
            let Some(en) = enumerator() else {
                let _ = ready_tx.send(Err("Windows audio device service not available".into()));
                return;
            };
            // Names of everything we've seen, so Removed / NotPresent events still carry a name.
            let mut known: HashMap<String, (String, Flow)> = HashMap::new();
            for flow in [eCapture, eRender] {
                for (id, name, _) in active_endpoints(&en, flow) {
                    known.insert(id, (name, decode_flow(flow).unwrap_or(Flow::Capture)));
                }
            }
            let client: IMMNotificationClient = Notifier { tx: raw_tx }.into();
            if let Err(e) = unsafe { en.RegisterEndpointNotificationCallback(&client) } {
                let _ = ready_tx.send(Err(format!("can't watch audio devices: {e}")));
                return;
            }
            let _ = ready_tx.send(Ok(()));
            // Callbacks only queue raw ids; names are resolved here, outside the COM callback.
            while let Ok(raw) = raw_rx.recv() {
                let event = match raw {
                    Raw::Stop => break,
                    Raw::Added(id) => {
                        let (name, flow) = describe(&en, &id, &mut known);
                        DeviceEvent::Added { id, name, flow }
                    }
                    Raw::Removed(id) => {
                        let (name, flow) = describe(&en, &id, &mut known);
                        DeviceEvent::Removed { id, name, flow }
                    }
                    Raw::State(id, state) => {
                        let (name, flow) = describe(&en, &id, &mut known);
                        DeviceEvent::StateChanged { id, name, flow, state: decode_state(state) }
                    }
                    Raw::Default(flow, role, id) => {
                        let (Some(flow), Some(role)) = (decode_flow(flow), decode_role(role)) else { continue };
                        let name = id.as_ref().and_then(|id| describe(&en, id, &mut known).0);
                        DeviceEvent::DefaultChanged { flow, role, id, name }
                    }
                };
                if tx.send(event).is_err() {
                    break;
                }
            }
            let _ = unsafe { en.UnregisterEndpointNotificationCallback(&client) };
        })?;
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(DeviceWatcher { events, stop, thread: Some(thread) }),
        Ok(Err(e)) => Err(e.into()),
        Err(_) => Err("device watcher thread exited".into()),
    }
}

/// Handle for [`watch_devices`]. Read events from `events`; dropping it unregisters and joins the thread.
pub struct DeviceWatcher {
    pub events: Receiver<DeviceEvent>,
    stop: Sender<Raw>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for DeviceWatcher {
    fn drop(&mut self) {
        let _ = self.stop.send(Raw::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Pure helpers (unit-tested without devices)

/// `PKEY_AudioEndpoint_Disable_SysFx`: 0 = enhancements enabled, 1 = disabled.
const PKEY_DISABLE_SYSFX: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
    pid: 5,
};
/// `PKEY_Device_FriendlyName`.
const PKEY_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};
const DISABLE_SYSFX_VALUE: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";
/// FX property set: pids 1/2 = pre/post-mix (Vista-era LFX/GFX), 5/6/7 = stream/mode/endpoint effect CLSIDs
/// (Windows 8.1+), 13/14/15 = composite stream/mode/endpoint effects (Windows 10 1803+). Any of them present
/// means the driver installs effect APOs on this endpoint.
const FX_EFFECT_VALUES: &[&str] = &[
    "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},1",
    "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},2",
    "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},5",
    "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},6",
    "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},7",
    "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},13",
    "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},14",
    "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},15",
];

/// Combines the Disable_SysFx setting (`None` = not set) with whether effect APOs are registered
/// (`None` = couldn't tell). An unset setting means Windows' default: enabled.
pub(crate) fn decide_enhancements(disable_sysfx: Option<u32>, effects_installed: Option<bool>) -> Enhancements {
    match (disable_sysfx, effects_installed) {
        (Some(v), _) if v != 0 => Enhancements::Off,
        (_, Some(false)) => Enhancements::NoEffects,
        (_, Some(true)) | (Some(_), None) => Enhancements::On,
        (None, None) => Enhancements::Unknown,
    }
}


/// "C:\\Users\\x\\AppData\\Local\\Discord\\app-1.0\\Discord.exe" -> "Discord.exe".
pub(crate) fn exe_name(path: &str) -> Option<String> {
    let name = path.rsplit(['\\', '/']).next()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Registry key of an endpoint: id "{0.0.1.00000000}.{guid}" ->
/// "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\Capture\\{guid}".
pub(crate) fn endpoint_registry_key(id: &str) -> Option<String> {
    let (prefix, guid) = id.split_once("}.")?;
    let flow = match prefix.strip_prefix('{')?.split('.').nth(2)? {
        "0" => "Render",
        "1" => "Capture",
        _ => return None,
    };
    let valid = guid.len() == 38 && guid.starts_with('{') && guid.ends_with('}');
    valid.then(|| format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\{flow}\\{guid}"))
}

pub(crate) fn decode_state(state: u32) -> DeviceState {
    match state {
        1 => DeviceState::Active,
        2 => DeviceState::Disabled,
        4 => DeviceState::NotPresent,
        8 => DeviceState::Unplugged,
        s => DeviceState::Other(s),
    }
}

fn decode_flow(flow: EDataFlow) -> Option<Flow> {
    match flow {
        f if f == eRender => Some(Flow::Render),
        f if f == eCapture => Some(Flow::Capture),
        _ => None,
    }
}

fn decode_role(role: ERole) -> Option<Role> {
    match role {
        r if r == eConsole => Some(Role::Console),
        r if r == eMultimedia => Some(Role::Multimedia),
        r if r == eCommunications => Some(Role::Communications),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------------------
// COM plumbing

/// Initializes COM (MTA) for the current thread and uninitializes it on drop, if init succeeded.
struct Com(bool);

impl Com {
    fn init() -> Self {
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// Runs `f` on a fresh thread with COM initialized, independent of the caller's apartment.
fn on_com_thread<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    thread::scope(|s| {
        s.spawn(|| {
            let _com = Com::init();
            f()
        })
        .join()
        .expect("winaudio COM thread panicked")
    })
}

fn enumerator() -> Option<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()
}

/// Takes ownership of a COM-allocated string.
fn take_pwstr(p: PWSTR) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let s = unsafe { p.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    s
}

fn device_id(dev: &IMMDevice) -> Option<String> {
    take_pwstr(unsafe { dev.GetId() }.ok()?)
}

fn device_name(dev: &IMMDevice) -> Option<String> {
    let store: IPropertyStore = unsafe { dev.OpenPropertyStore(STGM_READ) }.ok()?;
    let v: PROPVARIANT = unsafe { store.GetValue(&PKEY_FRIENDLY_NAME) }.ok()?;
    if v.is_empty() {
        return None;
    }
    windows::core::BSTR::try_from(&v).ok().map(|b| b.to_string())
}

fn device_flow(dev: &IMMDevice) -> Option<Flow> {
    let ep: IMMEndpoint = dev.cast().ok()?;
    decode_flow(unsafe { ep.GetDataFlow() }.ok()?)
}

fn default_id(en: &IMMDeviceEnumerator, role: ERole) -> Option<String> {
    device_id(&unsafe { en.GetDefaultAudioEndpoint(eCapture, role) }.ok()?)
}

/// (id, friendly name, device) of each active endpoint of one flow.
fn active_endpoints(en: &IMMDeviceEnumerator, flow: EDataFlow) -> Vec<(String, String, IMMDevice)> {
    let Ok(list) = (unsafe { en.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) }) else { return Vec::new() };
    let count = unsafe { list.GetCount() }.unwrap_or(0);
    (0..count)
        .filter_map(|i| {
            let dev = unsafe { list.Item(i) }.ok()?;
            let id = device_id(&dev)?;
            let name = device_name(&dev).unwrap_or_else(|| "<unnamed>".into());
            Some((id, name, dev))
        })
        .collect()
}

/// Finds an active capture endpoint by name (or the default mic) and runs `f` on it, on a COM thread.
fn with_capture_device<T: Send>(query: Option<&str>, f: impl FnOnce(&IMMDevice, &str) -> T + Send) -> Option<T> {
    on_com_thread(|| {
        let en = enumerator()?;
        let (id, dev) = match query {
            Some(q) => {
                let mut mics = active_endpoints(&en, eCapture);
                let names: Vec<&str> = mics.iter().map(|(_, name, _)| name.as_ref()).collect();
                let i = match_name(&names, q)?;
                let (id, _, d) = mics.swap_remove(i);
                (id, d)
            }
            None => {
                let dev = unsafe { en.GetDefaultAudioEndpoint(eCapture, eConsole) }.ok()?;
                (device_id(&dev)?, dev)
            }
        };
        Some(f(&dev, &id))
    })
}

fn read_enhancements(dev: &IMMDevice, id: &str) -> Enhancements {
    let key = endpoint_registry_key(id);
    let from_store = unsafe { dev.OpenPropertyStore(STGM_READ) }
        .ok()
        .and_then(|s| unsafe { s.GetValue(&PKEY_DISABLE_SYSFX) }.ok())
        .filter(|v| !v.is_empty())
        .and_then(|v| u32::try_from(&v).ok());
    // The setting lives in the endpoint's FxProperties key; the property store doesn't always merge it in.
    let fx = key.as_ref().map(|k| format!("{k}\\FxProperties"));
    let disable = from_store.or_else(|| fx.as_deref().and_then(|k| reg_dword(k, DISABLE_SYSFX_VALUE)));
    let effects = fx.as_deref().and_then(effects_installed);
    decide_enhancements(disable, effects)
}

/// `Some(true)` if any effect value exists under the FxProperties key, `Some(false)` if none (or the key
/// doesn't exist), `None` if the registry refused.
fn effects_installed(fx_key: &str) -> Option<bool> {
    let key = HSTRING::from(fx_key);
    let mut any_error = false;
    for value in FX_EFFECT_VALUES {
        let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &key, &HSTRING::from(*value), RRF_RT_ANY, None, None, None) };
        if r == ERROR_SUCCESS {
            return Some(true);
        }
        any_error |= r != ERROR_FILE_NOT_FOUND;
    }
    (!any_error).then_some(false)
}

fn reg_dword(key: &str, value: &str) -> Option<u32> {
    let mut data = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    (r == ERROR_SUCCESS).then_some(data)
}

fn sessions(dev: &IMMDevice) -> Vec<AppSession> {
    let Ok(mgr) = (unsafe { dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }) else { return Vec::new() };
    let Ok(list) = (unsafe { mgr.GetSessionEnumerator() }) else { return Vec::new() };
    let count = unsafe { list.GetCount() }.unwrap_or(0);
    let mut apps: Vec<AppSession> = Vec::new();
    for i in 0..count {
        let Ok(ctl) = (unsafe { list.GetSession(i) }) else { continue };
        let Ok(state) = (unsafe { ctl.GetState() }) else { continue };
        if state == AudioSessionStateExpired {
            continue;
        }
        let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
        // S_OK means the system-sounds session, which isn't an app.
        if unsafe { ctl2.IsSystemSoundsSession() } == windows::Win32::Foundation::S_OK {
            continue;
        }
        let Ok(pid) = (unsafe { ctl2.GetProcessId() }) else { continue };
        let active = state == AudioSessionStateActive;
        // One process can hold several sessions; report it once, active if any session is.
        if let Some(a) = apps.iter_mut().find(|a| a.pid == pid) {
            a.active |= active;
            continue;
        }
        apps.push(AppSession { pid, exe: process_exe(pid), active });
    }
    apps
}

fn process_exe(pid: u32) -> Option<String> {
    exe_name(&process_path(pid)?)
}

/// Full path of a running program. `None` if it can't be opened (protected or gone).
fn process_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, BOOL::from(false), pid) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) };
    let _ = unsafe { CloseHandle(handle) };
    ok.ok()?;
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

/// "File description" from a program's version info: the name Task Manager shows.
pub(crate) fn file_description(path: &str) -> Option<String> {
    let path = HSTRING::from(path);
    let size = unsafe { GetFileVersionInfoSizeW(&path, None) };
    if size == 0 {
        return None;
    }
    // u32s, so the block is aligned for what it holds.
    let mut info = vec![0u32; (size as usize).div_ceil(4)];
    unsafe { GetFileVersionInfoW(&path, 0, size, info.as_mut_ptr().cast()) }.ok()?;

    /// (address inside `info`, length in the item's own units).
    fn query(info: &[u32], what: &str) -> Option<(*const u16, usize)> {
        let (mut ptr, mut len) = (std::ptr::null_mut(), 0u32);
        let ok = unsafe { VerQueryValueW(info.as_ptr().cast(), &HSTRING::from(what), &mut ptr, &mut len) };
        (ok.as_bool() && !ptr.is_null() && len > 0).then_some((ptr as *const u16, len as usize))
    }
    // First language in the file: two u16s, language and code page (length in bytes).
    let (lang, bytes) = query(&info, "\\VarFileInfo\\Translation")?;
    if bytes < 4 {
        return None;
    }
    let (language, codepage) = unsafe { (*lang, *lang.add(1)) };
    let (text, chars) = query(&info, &format!("\\StringFileInfo\\{language:04x}{codepage:04x}\\FileDescription"))?;
    let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, chars) });
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Name and flow for an event's device id: from the device if it still resolves, else from the cache.
fn describe(
    en: &IMMDeviceEnumerator,
    id: &str,
    known: &mut HashMap<String, (String, Flow)>,
) -> (Option<String>, Option<Flow>) {
    let dev = unsafe { en.GetDevice(&HSTRING::from(id)) }.ok();
    let name = dev.as_ref().and_then(device_name);
    let flow = dev.as_ref().and_then(device_flow);
    if let (Some(n), Some(f)) = (&name, flow) {
        known.insert(id.to_string(), (n.clone(), f));
    }
    let cached = known.get(id);
    (name.or_else(|| cached.map(|c| c.0.clone())), flow.or_else(|| cached.map(|c| c.1)))
}

// ---------------------------------------------------------------------------------------------------------
// IMMNotificationClient

enum Raw {
    Added(String),
    Removed(String),
    State(String, u32),
    Default(EDataFlow, ERole, Option<String>),
    Stop,
}

/// Runs on Windows' notification threads: only copies the id and queues it. No COM calls, no waiting.
#[implement(IMMNotificationClient)]
struct Notifier {
    tx: Sender<Raw>,
}

fn pcwstr_string(p: &PCWSTR) -> Option<String> {
    if p.is_null() {
        return None;
    }
    unsafe { p.to_string() }.ok()
}

impl IMMNotificationClient_Impl for Notifier {
    fn OnDeviceStateChanged(&self, id: &PCWSTR, state: DEVICE_STATE) -> windows::core::Result<()> {
        if let Some(id) = pcwstr_string(id) {
            let _ = self.tx.send(Raw::State(id, state.0));
        }
        Ok(())
    }

    fn OnDeviceAdded(&self, id: &PCWSTR) -> windows::core::Result<()> {
        if let Some(id) = pcwstr_string(id) {
            let _ = self.tx.send(Raw::Added(id));
        }
        Ok(())
    }

    fn OnDeviceRemoved(&self, id: &PCWSTR) -> windows::core::Result<()> {
        if let Some(id) = pcwstr_string(id) {
            let _ = self.tx.send(Raw::Removed(id));
        }
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, id: &PCWSTR) -> windows::core::Result<()> {
        let _ = self.tx.send(Raw::Default(flow, role, pcwstr_string(id)));
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enhancements_decision() {
        assert_eq!(decide_enhancements(Some(1), Some(true)), Enhancements::Off);
        assert_eq!(decide_enhancements(Some(1), None), Enhancements::Off);
        assert_eq!(decide_enhancements(Some(0), Some(true)), Enhancements::On);
        assert_eq!(decide_enhancements(None, Some(true)), Enhancements::On); // unset = Windows default: enabled
        assert_eq!(decide_enhancements(Some(0), None), Enhancements::On);
        assert_eq!(decide_enhancements(Some(0), Some(false)), Enhancements::NoEffects);
        assert_eq!(decide_enhancements(None, Some(false)), Enhancements::NoEffects);
        assert_eq!(decide_enhancements(None, None), Enhancements::Unknown);
    }

    #[test]
    fn names_match_like_devices_rs() {
        assert_eq!(match_name(&["CABLE Output (VB-Audio Virtual Cable)"], "cable output"), Some(0));
        assert_eq!(match_name(&["Microphone (Fantech Leviosa)"], "LEVIOSA"), Some(0));
        assert_eq!(match_name(&["Microphone Array (Realtek(R) Audio)"], "leviosa"), None);
    }

    #[test]
    fn exe_names() {
        assert_eq!(exe_name(r"C:\Users\x\AppData\Local\Discord\app-1.0.9\Discord.exe").as_deref(), Some("Discord.exe"));
        assert_eq!(exe_name("obs64.exe").as_deref(), Some("obs64.exe"));
        assert_eq!(exe_name("C:/Program Files/obs-studio/bin/64bit/obs64.exe").as_deref(), Some("obs64.exe"));
        assert_eq!(exe_name(r"C:\dir\"), None);
        assert_eq!(exe_name(""), None);
    }

    #[test]
    fn registry_keys_from_endpoint_ids() {
        let guid = "{8e7c4bb7-1f2a-4a4b-9d6e-2b1f6f3c9a10}";
        assert_eq!(
            endpoint_registry_key(&format!("{{0.0.1.00000000}}.{guid}")).unwrap(),
            format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\Capture\\{guid}")
        );
        assert!(endpoint_registry_key(&format!("{{0.0.0.00000000}}.{guid}")).unwrap().ends_with(&format!("Render\\{guid}")));
        assert_eq!(endpoint_registry_key("garbage"), None);
        assert_eq!(endpoint_registry_key("{0.0.1.00000000}.{short}"), None);
        assert_eq!(endpoint_registry_key(&format!("{{0.0.7.00000000}}.{guid}")), None);
    }

    #[test]
    fn device_states() {
        assert_eq!(decode_state(1), DeviceState::Active);
        assert_eq!(decode_state(8), DeviceState::Unplugged);
        assert_eq!(decode_state(4), DeviceState::NotPresent);
        assert_eq!(decode_state(2), DeviceState::Disabled);
        assert_eq!(decode_state(16), DeviceState::Other(16));
    }

    #[test]
    fn flows_and_roles() {
        assert_eq!(decode_flow(eCapture), Some(Flow::Capture));
        assert_eq!(decode_flow(eRender), Some(Flow::Render));
        assert_eq!(decode_role(eCommunications), Some(Role::Communications));
    }

    #[test]
    fn property_decoding() {
        // The same conversions read_enhancements / device_name use on real property values.
        assert_eq!(u32::try_from(&PROPVARIANT::from(1u32)).unwrap(), 1);
        assert_eq!(u32::try_from(&PROPVARIANT::from(0u32)).unwrap(), 0);
        assert!(PROPVARIANT::new().is_empty());
        assert_eq!(windows::core::BSTR::try_from(&PROPVARIANT::from("CABLE Output")).unwrap().to_string(), "CABLE Output");
    }

    /// CI has no audio devices: everything must come back empty / unknown, never panic or error.
    #[test]
    fn no_devices_is_empty_not_an_error() {
        let details = capture_details();
        println!("capture endpoints here: {}", details.len());
        assert!(apps_using("no such device 7f3a").is_empty());
        assert_eq!(find_capture(Some("no such device 7f3a")), None);
        assert_eq!(enhancements(Some("no such device 7f3a")), Enhancements::Unknown);
        let _ = enhancements(None);
        // Registering for notifications works even with no devices; dropping must not hang.
        if let Ok(w) = watch_devices() {
            let _ = w.events.try_recv();
            drop(w);
        }
    }

    #[test]
    fn program_names_come_from_the_file() {
        // Present on every Windows, CI included.
        let name = file_description("C:\\Windows\\explorer.exe");
        println!("explorer.exe is \"{}\"", name.as_deref().unwrap_or("?"));
        assert!(name.is_some_and(|n| n.contains("Explorer")));
        assert_eq!(file_description("C:\\Windows\\win.ini"), None);
        assert_eq!(file_description("C:\\no\\such.exe"), None);
        let _ = mic_apps(); // no devices: empty, never a panic
        let open = open_apps(); // may be none (CI)
        for (i, a) in open.iter().enumerate() {
            assert!(!a.name.is_empty() && !a.exe.contains('\\'), "{a:?}");
            assert!(open[..i].iter().all(|b| !b.exe.eq_ignore_ascii_case(&a.exe)), "one entry per program: {a:?}");
        }
    }
}
