// Thin wrappers over the Rust commands in crates/cast-app/src.
import { invoke as tauriInvoke } from '@tauri-apps/api/core';
import { listen as tauriListen } from '@tauri-apps/api/event';

// Opened in a plain browser (no Tauri): run on made-up data, so the UI can be looked at and tested
// without a mic or a build of the engine. The app itself never loads this file.
const demo = '__TAURI_INTERNALS__' in window ? null : import('./demo.js');
const invoke = (cmd, args) => (demo ? demo.then((d) => d.invoke(cmd, args)) : tauriInvoke(cmd, args));
const listen = (event, fn) => (demo ? demo.then((d) => d.listen(event, fn)) : tauriListen(event, fn));

// Engine (host.rs). Events: stats, scan-progress, scan-done.
export const listDevices = () => invoke('list_devices');
export const presets = () => invoke('presets');
export const start = (opts) =>
  invoke('start', {
    input: opts.input ?? null,
    output: opts.output ?? null,
    engine: opts.engine,
    params: opts.params,
    buffer: opts.buffer ?? null,
  });
export const stop = () => invoke('stop');
/** Opens VB-Audio's own VB-CABLE setup; resolves when it is closed. */
export const installCable = () => invoke('install_cable');
export const setMonitor = (device, levelDb) => invoke('set_monitor', { device: device ?? null, levelDb });
export const setParams = (params) => invoke('set_params', { params });
export const setBypass = (on) => invoke('set_bypass', { on });
export const saveMyMic = (params, input) => invoke('save_my_mic', { params, input: input ?? null });
export const scanInfo = () => invoke('scan_info');
export const scan = (input, base) => invoke('scan', { input: input ?? null, base });
export const scanCancel = () => invoke('scan_cancel');
/** Hear the clip raw or through params; next = styles to get ready meanwhile. Events: preview, preview-clip. */
export const previewPlay = (processed, params, next, output) =>
  invoke('preview_play', { processed, params, next, output: output ?? null });
export const previewStop = () => invoke('preview_stop');
export const previewClear = () => invoke('preview_clear');
/** Up to 10 s of the mic as the new clip, in memory. Event: record. */
export const recordStart = (input) => invoke('record_start', { input: input ?? null });
export const recordStop = () => invoke('record_stop');

// The user's own styles (styles.rs) and the terms (terms.rs).
export const getStyles = () => invoke('get_styles');
/** -> { id, styles }. id null = a new style. */
export const saveStyle = ({ id, name, icon, params }) => invoke('save_style', { id: id ?? null, name, icon, params });
export const setWheel = (ids) => invoke('set_wheel', { ids });
export const deleteStyle = (id) => invoke('delete_style', { id });
/** -> { version, accepted, updated } */
/** True if the first-launch opening should play now; the mic then stays closed until endOpening(). */
export const beginOpening = (again, full) => invoke('begin_opening', { again, full });
export const endOpening = () => invoke('end_opening');
export const getTerms = () => invoke('get_terms');
export const acceptTerms = (version) => invoke('accept_terms', { version });
export const quitApp = () => invoke('quit_app');

// Tray and hotkeys (tray.rs, hotkeys.rs). Events: app-status, engine-error.
export const appStatus = () => invoke('app_status');
export const setMuted = (muted) => invoke('set_muted', { muted });
export const getHotkeys = () => invoke('get_hotkeys');
export const setHotkeys = (hotkeys, muteOverlay) =>
  invoke('set_hotkeys', { hotkeys, muteOverlay: muteOverlay ?? null });
export const getAppSettings = () => invoke('get_app_settings');
export const setAppSettings = (settings) => invoke('set_app_settings', settings);

// Auto presets (auto.rs). Events: auto-switch, input-gone, input-back.
export const getProfiles = () => invoke('get_profiles');
export const setAppRule = (exe, preset) => invoke('set_app_rule', { exe, preset });
export const removeAppRule = (exe) => invoke('remove_app_rule', { exe });
export const setAuto = (enabled) => invoke('set_auto', { enabled });
/** -> [{ exe, name, using_mic }]: open now or using a microphone. */
export const listApps = () => invoke('list_apps');

// Updates (updates.rs). The check at launch can be turned off. Event: update-progress (0-100).
/** -> { current, latest, up_to_date, url, notes, can_install }; the check at launch rejects while it is off. */
export const checkForUpdate = (manual = false) => invoke('check_for_update', { manual });
/** Downloads, checks and opens the new setup; Cast quits and comes back updated. */
export const installUpdate = () => invoke('install_update');
export const getUpdateSetting = () => invoke('get_update_setting');
export const setUpdateSetting = (enabled) => invoke('set_update_setting', { enabled });

/** -> { current, seen }: this version, and the one this PC last showed "What's new" for (or null). */
export const versions = () => invoke('versions');
export const versionSeen = () => invoke('version_seen');

/** Subscribe to an event; returns a function that unsubscribes. */
export function on(event, handler) {
  const pending = listen(event, (e) => handler(e.payload));
  return () => pending.then((unlisten) => unlisten());
}
