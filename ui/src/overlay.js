// The always-on-top "Muted" pill (crates/cast-app/src/tray.rs shows and hides this window).
// With push-to-talk on, it also says which key to hold.
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

const hint = document.getElementById('hint');
const show = (status) => {
  hint.textContent = status?.push_to_talk ? `hold ${status.push_to_talk} to talk` : '';
};

invoke('app_status').then(show).catch(() => {});
listen('app-status', (e) => show(e.payload));
