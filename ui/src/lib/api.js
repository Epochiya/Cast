// Thin wrappers over the Rust commands in crates/cast-app/src/host.rs.
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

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
export const setMonitor = (device, levelDb) => invoke('set_monitor', { device: device ?? null, levelDb });
// Tray, mute and hotkeys (crates/cast-app/src/tray.rs, hotkeys.rs).
export const appStatus = () => invoke('app_status');
export const setMuted = (muted) => invoke('set_muted', { muted });
export const getHotkeys = () => invoke('get_hotkeys');
export const setHotkeys = (hotkeys, muteOverlay) => invoke('set_hotkeys', { hotkeys, muteOverlay });
export const setParams = (params) => invoke('set_params', { params });
export const saveMyMic = (params, input) => invoke('save_my_mic', { params, input: input ?? null });
export const scanInfo = () => invoke('scan_info');
export const scan = (input, base) => invoke('scan', { input: input ?? null, base });
export const previewPlay = (processed) => invoke('preview_play', { processed });
export const previewStop = () => invoke('preview_stop');

// Tray and hotkeys (crates/cast-app/src/tray.rs, hotkeys.rs). Events: app-status, engine-error.
export const appStatus = () => invoke('app_status');
export const setMuted = (muted) => invoke('set_muted', { muted });
export const getHotkeys = () => invoke('get_hotkeys');
export const setHotkeys = (hotkeys, muteOverlay) =>
  invoke('set_hotkeys', { hotkeys, muteOverlay: muteOverlay ?? null });

// Auto presets (crates/cast-app/src/auto.rs). Events: auto-switch, input-gone, input-back.
export const getProfiles = () => invoke('get_profiles');
export const setAppRule = (exe, preset) => invoke('set_app_rule', { exe, preset });
export const removeAppRule = (exe) => invoke('remove_app_rule', { exe });
export const setAuto = (enabled) => invoke('set_auto', { enabled });

/** Subscribe to an event; returns a function that unsubscribes. */
export function on(event, handler) {
  const pending = listen(event, (e) => handler(e.payload));
  return () => pending.then((unlisten) => unlisten());
}

// Optional update check (off by default; crates/cast-app/src/updates.rs).
/** -> { current, latest, up_to_date, url, notes }; rejects while the setting is off. */
export const checkForUpdate = () => invoke('check_for_update');
export const getUpdateSetting = () => invoke('get_update_setting');
export const setUpdateSetting = (enabled) => invoke('set_update_setting', { enabled });
