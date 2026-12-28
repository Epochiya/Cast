// A stand-in for the engine when the UI is opened in a plain browser. Never loaded by the app.
const listeners = {};
const emit = (event, payload) => (listeners[event] ?? []).forEach((fn) => fn({ payload: structuredClone(payload) }));

const params = (over = {}) => ({
  intensity: 'balanced',
  input_gain_db: 0,
  highpass: { enabled: false, hz: 80 },
  hum: { enabled: false, mains_hz: 50, harmonics: 4 },
  denoise: { max_reduction_db: 30 },
  voices: { enabled: false },
  expander: { enabled: true, threshold_db: -50, ratio: 2, range_db: 10, release_ms: 150 },
  plosive: { enabled: true, threshold_db: -22, max_reduction_db: 9, cutoff_hz: 150 },
  eq: { enabled: true, boom_db: 0, mud_db: -2, box_db: -1.5, harsh_db: 0, air_db: 1.5 },
  deesser: { enabled: true, threshold_db: -32, max_reduction_db: 6, freq_hz: 5500 },
  compressor: { enabled: true, threshold_db: -22, ratio: 3, knee_db: 6, attack_ms: 8, release_ms: 120, makeup_db: 3 },
  tone: { warmth_db: 1.5, presence_db: 2 },
  breath: { enabled: true, reduction_db: 6 },
  agc: { enabled: true, target_lufs: -16, max_gain_db: 9, max_cut_db: 6 },
  limiter: { enabled: true, ceiling_dbtp: -1, release_ms: 60 },
  idle: { enabled: true, after_ms: 1500 },
  ...over,
});
const names = ['podcast', 'natural', 'gaming', 'streamer', 'meeting', 'off'];
const presets = names.map((id) => ({ id, label: id, params: params(id === 'natural' ? { eq: { ...params().eq, enabled: false } } : {}) }));
const cable = 'CABLE Input (VB-Audio Virtual Cable)';
const status = { running: false, muted: false, bypassed: false, preset: 'podcast', push_to_talk: null };
const profiles = { auto: false, paused: false, active: null, fallback: 'podcast', apps: [], mics: [] };
let hotkeys = { hotkeys: { toggle_mute: 'Ctrl+Shift+M', push_to_talk: '', toggle_power: 'Ctrl+Alt+Shift+C', cycle_preset: 'Ctrl+Alt+Shift+P' }, mute_overlay: true, errors: [] };
let app = { start_with_windows: false, close_to_tray: true, resume_on_launch: true };
let updates = true;
let engine = 'dfn3-ll';
let before = null;
let scanning = 0;
let play = null;
let rec = null;
const clipBars = (k) => Array.from({ length: 56 }, (_, i) => Math.abs(Math.sin(i * 0.29 + k) * Math.sin(i * 1.9)));
const query = new URLSearchParams(location.search);
let terms = { version: 'demo', accepted: !query.has('terms'), updated: query.get('terms') === 'changed' };
let styles = { wheel: ['my-mic', 'podcast', 'gaming'], styles: [] };

setInterval(() => {
  if (!status.running) return;
  const t = performance.now() / 1000;
  const voice = Math.max(0, Math.sin(t * 1.15) + 0.5) * (0.5 + 0.5 * Math.abs(Math.sin(t * 7.3) * Math.sin(t * 3.1)));
  const db = -46 + 34 * Math.min(1, voice) + Math.random() * 3;
  emit('stats', {
    in_db: db, out_db: status.muted ? -120 : status.bypassed ? db : voice > 0.05 ? db + 9 : -58,
    lufs: status.muted ? -70 : -16.4 + Math.sin(t), latency_ms: 63, ai_cpu_pct: 7, engine, fell_back: false,
    noise_in_db: -48, noise_out_db: status.bypassed ? -48 : -67, muted: status.muted, bypassed: status.bypassed,
    compressor_gr: 3, limiter_gr: 0, agc_db: 2, dropouts: 0, late_blocks: 0,
  });
}, 33);

const changed = () => emit('app-status', status);
const report = () => ({
  bandwidth_hz: 15800, snr_db: 31, reverb_s: 0.6, clipping: false, speech_peak_dbfs: -24, speech_found: true, listened: { before: 1.8, after: 3.2, versions: 8, voice_secs: 14 }, tone: {},
  grades: { mic: 'A', noise: 'B', tone: 'B', room: 'C', level: 'C', overall: 'B' },
  actions: ['Raised your mic by 12 dB', 'Cut 2 dB of mud around 300 Hz', 'Softened sharp "s" sounds'],
  tips: ['Hang a curtain or put a rug behind you.', 'Move a hand closer to the mic.'],
  params: params({ input_gain_db: 12 }),
});

const commands = {
  list_devices: () => ({
    inputs: [{ name: 'Microphone (USB Audio)', is_default: true, usable: true }],
    outputs: [{ name: cable }, { name: 'Headphones (USB Audio)' }, { name: 'Speakers (Realtek)' }],
    virtual_output: query.has('nocable') ? null : cable,
  }),
  presets: () => presets,
  start: (a) => {
    engine = a.engine;
    status.running = true;
    changed();
    return { input: a.input ?? 'Microphone (USB Audio)', output: a.output ?? 'CABLE Input' };
  },
  get_terms: () => terms,
  begin_opening: ({ again }) => again || new URLSearchParams(location.search).has('opening'),
  end_opening: () => {},
  accept_terms: () => { terms.accepted = true; },
  get_styles: () => styles,
  save_style: ({ id, name, icon, params }) => {
    if (styles.styles.some((s) => s.name.toLowerCase() === name.trim().toLowerCase() && s.id !== id)) throw 'You already have a style with this name.';
    if (!id) {
      id = `style-${Date.now()}`;
      styles.styles.push({ id });
      presets.unshift({ id });
      if (styles.wheel.length < 8) styles.wheel.push(id);
    }
    Object.assign(styles.styles.find((s) => s.id === id), { name: name.trim(), icon });
    Object.assign(presets.find((p) => p.id === id), { label: name, params });
    return { id, styles };
  },
  set_wheel: ({ ids }) => { styles.wheel = ids; return styles; },
  delete_style: ({ id }) => {
    styles = { wheel: styles.wheel.filter((w) => w !== id), styles: styles.styles.filter((s) => s.id !== id) };
    presets.splice(presets.findIndex((p) => p.id === id), 1);
    profiles.apps.forEach((r) => r.preset === id && (r.preset = 'podcast'));
    return styles;
  },
  install_cable: () => new Promise((done) => setTimeout(done, 1500)),
  stop: () => { status.running = false; changed(); },
  set_bypass: ({ on }) => { status.bypassed = on; changed(); },
  set_muted: ({ muted }) => { status.muted = muted; changed(); },
  app_status: () => status,
  save_my_mic: ({ params }) => { presets.unshift({ id: 'my-mic', label: 'My mic', params }); return null; },
  scan_info: () => ({ silence_secs: 8, speech_secs: 18, script: 'Sunny mornings start slowly here. I pour a big cup of black coffee, open the window, and listen to the busy street below.' }),
  scan: () => {
    const run = ++scanning;
    const step = (phase, left) => {
      if (run !== scanning) return;
      if (left < 0) {
        if (phase === 'quiet') return step('reading', 18);
        emit('scan-progress', { phase: 'analyzing' });
        for (let done = 0; done <= 8; done++) setTimeout(() => run === scanning && emit('scan-progress', { phase: 'listening', done, of: 8 }), 600 + done * 250);
        return setTimeout(() => run === scanning && (emit('preview-clip', clipBars(1)), emit('scan-done', { report: report(), error: null })), 2900);
      }
      emit('scan-progress', { phase, left });
      setTimeout(() => step(phase, left - 0.5), 60);
    };
    step('quiet', 8);
  },
  scan_cancel: () => { scanning++; },
  preview_play: ({ processed }) => {
    if (!play) {
      play = { at: 0, processed };
      play.timer = setInterval(() => {
        play.at += 0.1;
        const on = play.at < 6;
        emit('preview', { loading: false, playing: on, processed: play.processed, position: play.at, duration: 6, error: null });
        if (!on) commands.preview_stop();
      }, 100);
    }
    play.processed = processed;
  },
  preview_stop: () => { clearInterval(play?.timer); play = null; emit('preview', { loading: false, playing: false, position: 0, duration: 0, error: null }); },
  preview_clear: () => { commands.preview_stop(); commands.record_stop(); },
  record_start: () => {
    let left = 10;
    rec = setInterval(() => ((left -= 0.1) > 0 ? emit('record', { left, error: null }) : commands.record_stop()), 100);
  },
  record_stop: () => {
    if (!rec) return;
    clearInterval(rec);
    rec = null;
    emit('preview-clip', clipBars(3));
    emit('record', { left: null, error: null });
  },
  get_hotkeys: () => hotkeys,
  set_hotkeys: (a) => (hotkeys = { hotkeys: a.hotkeys, mute_overlay: a.muteOverlay ?? hotkeys.mute_overlay, errors: [] }),
  get_app_settings: () => app,
  set_app_settings: (a) => (app = { ...app, ...a }),
  // ?update: a new version; ?update=zip: this copy can't install it; ?update=bad: the download is refused.
  check_for_update: () => {
    const on = query.has('update');
    return { current: '0.1.2', latest: on ? '0.2.0' : '0.1.2', up_to_date: !on, url: on ? 'https://github.com/Epochiya/Cast/releases/tag/v0.2.0' : null, notes: null, can_install: on && query.get('update') !== 'zip' };
  },
  install_update: async () => {
    for (let p = 0; p <= 100; p += 4) {
      emit('update-progress', p);
      await new Promise((r) => setTimeout(r, 60));
      if (p === 60 && query.get('update') === 'bad') throw "The update isn't signed by Cast, so it wasn't opened.";
    }
  },
  // ?news=0.1.0: just updated from that version.
  versions: () => ({ current: '0.1.2', seen: query.get('news') ?? '0.1.2' }),
  version_seen: () => null,
  get_update_setting: () => updates,
  set_update_setting: ({ enabled }) => (updates = enabled),
  get_profiles: () => profiles,
  set_auto: ({ enabled }) => { profiles.auto = enabled; return profiles; },
  set_app_rule: ({ exe, preset }) => { profiles.apps = [...profiles.apps.filter((r) => r.exe !== exe), { exe, preset }]; return profiles; },
  remove_app_rule: ({ exe }) => { profiles.apps = profiles.apps.filter((r) => r.exe !== exe); return profiles; },
  list_apps: () => [
    { exe: 'Discord.exe', name: 'Discord', using_mic: true },
    { exe: 'cs2.exe', name: 'Counter-Strike 2', using_mic: false },
    { exe: 'chrome.exe', name: 'Google Chrome', using_mic: false },
    { exe: 'obs64.exe', name: 'OBS Studio', using_mic: false },
    { exe: 'Spotify.exe', name: 'Spotify', using_mic: false },
  ],
  // Demo only: an app starts or stops listening to Cast.
  demo_app: ({ exe }) => {
    const rule = profiles.apps.find((r) => r.exe === exe);
    if (rule) before ??= status.preset;
    profiles.active = rule ? { source: 'app', label: rule.preset, reason: `${exe} is using Cast Mic`, warning: null } : null;
    if (rule) emit('auto-switch', profiles.active);
    status.preset = rule ? rule.preset : before;
    changed();
    if (!rule) {
      before = null;
      emit('auto-switch', { source: 'back', label: '', reason: '', warning: null });
    }
  },
};

export const invoke = async (cmd, args = {}) => structuredClone((await commands[cmd]?.(args)) ?? null);
export async function listen(event, fn) {
  (listeners[event] ??= []).push(fn);
  return () => (listeners[event] = listeners[event].filter((f) => f !== fn));
}
window.castDemo = invoke;
