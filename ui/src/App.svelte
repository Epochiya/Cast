<script>
  import { onMount } from 'svelte';
  import * as api from './lib/api.js';
  import Home from './lib/Home.svelte';
  import Scan from './lib/Scan.svelte';
  import Results from './lib/Results.svelte';

  const DEFAULTS = { input: '', output: '', engine: 'dfn3', presetId: 'podcast', intensity: 'balanced', voices: false };
  const HISTORY = 240; // ~8 s of meter history at 30 updates/s

  function loadSettings() {
    try {
      return { ...DEFAULTS, ...JSON.parse(localStorage.getItem('cast.settings') ?? '{}') };
    } catch {
      return { ...DEFAULTS };
    }
  }

  let screen = $state('home');
  let settings = $state(loadSettings());
  let devices = $state({ inputs: [], outputs: [], virtual_output: null });
  let presetList = $state([]);
  let running = $state(false);
  let busy = $state(false);
  let info = $state(null);
  let stats = $state(null);
  let error = $state('');
  let report = $state(null);
  let scanInfo = $state(null);

  // Meter history: plain typed arrays, drawn by canvas every frame (not reactive state).
  const history = {
    in: new Float32Array(HISTORY).fill(-60),
    out: new Float32Array(HISTORY).fill(-60),
    pos: 0,
  };

  let params = $derived.by(() => {
    const p = presetList.find((x) => x.id === settings.presetId) ?? presetList.find((x) => x.id === 'podcast');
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
    if (running && params) api.setParams($state.snapshot(params)).catch((e) => (error = String(e)));
  });

  async function refresh() {
    try {
      [devices, presetList] = await Promise.all([api.listDevices(), api.presets()]);
    } catch (e) {
      error = String(e);
    }
  }

  onMount(() => {
    refresh();
    api.scanInfo().then((i) => (scanInfo = i));
    const offStats = api.on('stats', (s) => {
      stats = s;
      history.in[history.pos] = s.in_db;
      history.out[history.pos] = s.out_db;
      history.pos = (history.pos + 1) % HISTORY;
    });
    return offStats;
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
        history.in.fill(-60);
        history.out.fill(-60);
      } else if (params) {
        info = await api.start({
          input: settings.input || null,
          output: settings.output || null,
          engine: settings.engine,
          params: $state.snapshot(params),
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
  {#if screen === 'home'}
    <Home
      bind:settings
      {devices}
      presets={presetList}
      {running}
      {busy}
      {info}
      {stats}
      {error}
      {history}
      onToggle={toggle}
      onScan={startScan}
      onRefresh={refresh}
    />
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
