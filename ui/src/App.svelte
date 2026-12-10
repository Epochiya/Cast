<script>
  import { onMount } from 'svelte';
  import * as api from './lib/api.js';
  import TopBar from './lib/TopBar.svelte';
  import Home from './lib/Home.svelte';
  import Chain from './lib/Chain.svelte';
  import Settings from './lib/Settings.svelte';
  import Scan from './lib/Scan.svelte';
  import Results from './lib/Results.svelte';

  const DEFAULTS = {
    input: '',
    output: '',
    engine: 'dfn3',
    presetId: 'podcast',
    intensity: 'balanced',
    voices: false,
    buffer: 20,
    monitor: { enabled: false, device: '', level_db: -6 },
    custom: null, // the "Custom" preset, made by editing the Chain screen
  };
  const HISTORY = 240; // ~8 s of meter history at 30 updates/s

  function loadSettings() {
    try {
      const saved = JSON.parse(localStorage.getItem('cast.settings') ?? '{}');
      return { ...DEFAULTS, ...saved, monitor: { ...DEFAULTS.monitor, ...(saved.monitor ?? {}) } };
    } catch {
      return structuredClone(DEFAULTS);
    }
  }

  let screen = $state('home');
  let settings = $state(loadSettings());
  let devices = $state({ inputs: [], outputs: [], virtual_output: null });
  let presetList = $state([]);
  let running = $state(false);
  let muted = $state(false);
  let pttKey = $state(null);
  let busy = $state(false);
  let info = $state(null);
  let stats = $state(null);
  let error = $state('');
  let monitorError = $state('');
  let report = $state(null);
  let scanInfo = $state(null);
  let autoActive = $state(null); // last `auto-switch` payload while running
  let inputGone = $state(null); // name of the unplugged mic
  // Set when the engine side (tray, hotkey, auto presets) changed the preset: the UI follows it
  // without sending the settings back, which would count as a manual pick and pause auto presets.
  let followingEngine = false;

  // Meter history: plain typed arrays, drawn by canvas every frame (not reactive state).
  const history = {
    in: new Float32Array(HISTORY).fill(-60),
    out: new Float32Array(HISTORY).fill(-60),
    pos: 0,
  };

  let allPresets = $derived(
    settings.custom ? [{ id: 'custom', label: 'Custom', params: settings.custom }, ...presetList] : presetList,
  );

  let params = $derived.by(() => {
    const p = allPresets.find((x) => x.id === settings.presetId) ?? allPresets.find((x) => x.id === 'podcast');
    return p ? { ...p.params, intensity: settings.intensity, voices: { enabled: settings.voices } } : null;
  });

  $effect(() => {
    try {
      localStorage.setItem('cast.settings', JSON.stringify(settings));
    } catch {
      /* storage unavailable: settings just won't persist */
    }
  });

  // Live knob changes while running.
  $effect(() => {
    const p = params;
    const on = running;
    if (followingEngine) {
      followingEngine = false;
      return;
    }
    if (on && p) api.setParams($state.snapshot(p)).catch((e) => (error = String(e)));
  });

  // Keep the headphone monitor in step with Settings while Cast is on.
  $effect(() => {
    const m = settings.monitor;
    const want = running && m.enabled && m.device ? m.device : null;
    const level = Number(m.level_db);
    if (!running) return;
    api
      .setMonitor(want, level)
      .then(() => (monitorError = ''))
      .catch((e) => (monitorError = String(e)));
  });

  /** A Chain edit: switch to "Custom" (starting from what is playing now) and set one knob. */
  function editChain(path, value) {
    if (path === 'voices.enabled') {
      settings.voices = value;
      return;
    }
    if (settings.presetId !== 'custom' || !settings.custom) {
      settings.custom = $state.snapshot(params);
      settings.presetId = 'custom';
    }
    const keys = path.split('.');
    let o = settings.custom;
    for (const k of keys.slice(0, -1)) o = o[k];
    o[keys.at(-1)] = value;
  }

  async function refresh() {
    try {
      [devices, presetList] = await Promise.all([api.listDevices(), api.presets()]);
    } catch (e) {
      error = String(e);
    }
  }

  /** The tray and global hotkeys can turn Cast on/off, mute it and change preset: follow them. */
  function applyStatus(s) {
    if (!s) return;
    if (running && !s.running) {
      info = null;
      stats = null;
      autoActive = null;
      inputGone = null;
      history.in.fill(-60);
      history.out.fill(-60);
    }
    running = s.running;
    muted = s.muted;
    pttKey = s.push_to_talk ?? null;
    if (s.preset && s.preset !== settings.presetId && allPresets.some((p) => p.id === s.preset)) {
      followingEngine = s.running;
      settings.presetId = s.preset;
    }
  }

  async function toggleMute() {
    try {
      await api.setMuted(!muted);
    } catch (e) {
      error = String(e);
    }
  }

  onMount(() => {
    refresh();
    api.scanInfo().then((i) => (scanInfo = i));
    api.appStatus().then(applyStatus).catch(() => {});
    const offs = [
      api.on('stats', (s) => {
        stats = s;
        history.in[history.pos] = s.in_db;
        history.out[history.pos] = s.out_db;
        history.pos = (history.pos + 1) % HISTORY;
      }),
      api.on('app-status', applyStatus),
      api.on('engine-error', (e) => (error = String(e))),
      api.on('auto-switch', (a) => (autoActive = a)),
      api.on('input-gone', (i) => (inputGone = i.name)),
      api.on('input-back', () => (inputGone = null)),
    ];
    return () => offs.forEach((off) => off());
  });

  async function toggle() {
    error = '';
    busy = true;
    try {
      if (running) {
        await api.stop();
        running = false;
        info = null;
        stats = null;
        autoActive = null;
        inputGone = null;
        history.in.fill(-60);
        history.out.fill(-60);
      } else if (params) {
        info = await api.start({
          input: settings.input || null,
          output: settings.output || null,
          engine: settings.engine,
          params: $state.snapshot(params),
          buffer: settings.buffer,
        });
        running = true;
      }
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  async function startScan() {
    error = '';
    if (running) await toggle(); // the scan listens to the raw mic
    report = null;
    screen = 'scan';
  }

  async function useScan() {
    try {
      const note = await api.saveMyMic($state.snapshot(report.params), settings.input || null);
      if (note) error = note;
      await refresh();
      settings.presetId = 'my-mic';
      screen = 'home';
    } catch (e) {
      error = String(e);
    }
  }
</script>

<main>
  {#if screen === 'home' || screen === 'chain' || screen === 'settings'}
    <TopBar {screen} onNav={(s) => (screen = s)} {running} {stats} />
  {/if}
  {#if screen === 'home'}
    <Home
      bind:settings
      {devices}
      presets={allPresets}
      {running}
      {muted}
      {pttKey}
      {busy}
      {info}
      {stats}
      {error}
      {autoActive}
      {inputGone}
      {history}
      onToggle={toggle}
      onMute={toggleMute}
      onScan={startScan}
      onRefresh={refresh}
    />
  {:else if screen === 'chain'}
    <Chain {params} onEdit={editChain} />
  {:else if screen === 'settings'}
    <Settings bind:settings {devices} {running} {monitorError} presets={presetList} />
  {:else if screen === 'scan'}
    <Scan
      info={scanInfo}
      input={settings.input || null}
      base={$state.snapshot(params)}
      onDone={(r) => {
        report = r;
        screen = 'results';
      }}
      onBack={() => (screen = 'home')}
    />
  {:else if screen === 'results' && report}
    <Results {report} onUse={useScan} onRescan={startScan} onBack={() => (screen = 'home')} />
  {/if}
</main>

<style>
  main {
    height: 100%;
    display: flex;
    flex-direction: column;
  }
</style>
