<script>
  import { onMount } from 'svelte';
  import * as api from './api.js';
  import Terms from './Terms.svelte';
  import KeyField from './KeyField.svelte';
  import Switch from './Switch.svelte';

  let { settings = $bindable(), devices, running, monitorError, onRefresh, onOpening, onUpdate, onNews } = $props();

  const virtual = (name) => /cable|virtual|voicemeeter|vb-audio/i.test(name); // no speakers behind it
  const ENGINES = [
    { id: 'dfn3-ll', label: 'Best', hint: 'DeepFilterNet 3 LL. Keeps the most of your voice and handles typing best, 10 ms.' },
    { id: 'dfn3', label: 'Light', hint: 'DeepFilterNet 3. Half the CPU, but 30 ms and rougher on quiet words.' },
    { id: 'dpdfnet2', label: 'Thorough', hint: 'DPDFNet-2. Removes the most, but adds 50 ms and uses most of a CPU core.' },
    { id: 'rnnoise', label: 'Lightest', hint: 'RNNoise. For slow PCs: hardly any CPU, 10 ms.' },
    { id: 'off', label: 'None', hint: 'No noise removal, only the rest of the chain.' },
  ];
  const BUFFERS = [
    { ms: 10, hint: 'Shortest delay. May crackle on a busy PC.' },
    { ms: 20, hint: 'Right for most PCs.' },
    { ms: 30, hint: 'Safer when the PC is busy.' },
    { ms: 40, hint: 'Most stable.' },
  ];
  const KEYS = [
    ['toggle_mute', 'Mute or unmute'],
    ['toggle_power', 'Turn Cast on or off'],
    ['push_to_talk', 'Push to talk', 'While set, you are muted unless you hold it'],
    ['cycle_preset', 'Next style on the wheel'],
  ];
  const OPTIONS = [
    ['start_with_windows', 'Start with Windows', 'Opens quietly in the tray'],
    ['resume_on_launch', 'Pick up where you left off', 'Turns Cast back on if it was on when you quit'],
    ['close_to_tray', 'Keep running when the window closes', 'Quit from the tray icon instead'],
  ];

  let hotkeys = $state(null);
  let overlay = $state(true);
  let keyErrors = $state([]);
  let app = $state(null);
  let updates = $state(null);
  let error = $state('');
  let reading = $state(null);

  let engineHint = $derived(ENGINES.find((e) => e.id === settings.engine)?.hint);
  let bufferHint = $derived(BUFFERS.find((b) => b.ms === settings.buffer)?.hint);

  function gotKeys(h) {
    hotkeys = h.hotkeys;
    overlay = h.mute_overlay;
    keyErrors = h.errors;
  }
  const fail = (e) => (error = String(e));

  onMount(() => {
    api.getHotkeys().then(gotKeys).catch((e) => (keyErrors = [String(e)]));
    api.getAppSettings().then((a) => (app = a)).catch(() => {});
    api.getUpdateSetting().then((u) => (updates = u)).catch(() => {});
  });

  async function saveKeys(next, badge = overlay) {
    try {
      gotKeys(await api.setHotkeys(next, badge));
    } catch (e) {
      keyErrors = [String(e)];
    }
  }
  const setKey = (id, value) => saveKeys({ ...$state.snapshot(hotkeys), [id]: value });
  const setOption = (id, on) =>
    api.setAppSettings({ ...$state.snapshot(app), [id]: on }).then((a) => (app = a)).catch(fail);
  let checking = $state(false);
  let checked = $state('');
  async function checkNow() {
    checking = true;
    try {
      const u = await api.checkForUpdate(true);
      checked = u.url ? `Cast ${u.latest} is out` : `You have the newest version, ${u.current}`;
      onUpdate(u.url ? u : null);
    } catch (e) {
      checked = String(e);
    } finally {
      checking = false;
    }
  }
  const setUpdates = (on) => api.setUpdateSetting(on).then((u) => (updates = u)).catch(fail);
</script>

<div class="page">
  <h1 class="in">Settings</h1>
  {#if error}<div class="notice bad" role="alert">{error}</div>{/if}

  <div class="grid">
    <section class="card in" style="--d: 0.06s">
      <div class="bar"><h2>Sound path</h2><button class="pill soft mini" onclick={onRefresh}>Refresh list</button></div>
      <label class="field">
        Microphone
        <select class="input" bind:value={settings.input}>
          <option value="">Windows default</option>
          {#each devices.inputs as d (d.name)}<option value={d.name}>{d.name}</option>{/each}
        </select>
      </label>
      <label class="field">
        Send clean voice to
        <select class="input" bind:value={settings.output}>
          <option value="">{devices.virtual_output ? `Virtual cable (${devices.virtual_output})` : 'Virtual cable (not installed)'}</option>
          {#each devices.outputs as d (d.name)}<option value={d.name}>{d.name}</option>{/each}
        </select>
        <small>In Discord, OBS or your game, pick CABLE Output as the microphone.</small>
      </label>
      <label class="field">
        Hear yourself through
        <select class="input" bind:value={settings.monitor.device}>
          <option value="">Whatever Windows plays through</option>
          {#each devices.outputs.filter((d) => !virtual(d.name)) as d (d.name)}<option value={d.name}>{d.name}</option>{/each}
        </select>
        <small>Headphones are best: on speakers, the mic hears you a second time.</small>
      </label>
      <label class="slide">
        <span>How loud</span>
        <input type="range" min="-30" max="6" step="1" bind:value={settings.monitor.level_db} />
        <span class="num">{settings.monitor.level_db} dB</span>
      </label>
      {#if monitorError}<div class="notice bad" role="alert">{monitorError}</div>{/if}
    </section>

    <section class="card in" style="--d: 0.12s">
      <h2>Hotkeys</h2>
      <small>They work everywhere, even in a game. Click one, then press the keys. Backspace clears it.</small>
      {#if hotkeys}
        {#each KEYS as [id, label, hint] (id)}
          <div class="line">
            <span>{label}{#if hint}<small>{hint}</small>{/if}</span>
            <KeyField {label} value={hotkeys[id]} onchange={(v) => setKey(id, v)} />
          </div>
        {/each}
      {/if}
      {#each keyErrors as e (e)}<div class="notice bad" role="alert">{e}</div>{/each}
    </section>

    <section class="card in" style="--d: 0.18s">
      <h2>Noise engine</h2>
      <label class="field">
        Which AI removes the noise
        <select class="input" bind:value={settings.engine}>
          {#each ENGINES as e (e.id)}<option value={e.id}>{e.label}</option>{/each}
        </select>
        <small>{engineHint}</small>
      </label>
      <div class="field">
        <span id="buffer">Safety buffer</span>
        <div class="seg" role="radiogroup" aria-labelledby="buffer">
          {#each BUFFERS as b (b.ms)}
            <button role="radio" aria-checked={settings.buffer === b.ms} class:on={settings.buffer === b.ms} onclick={() => (settings.buffer = b.ms)}>{b.ms} ms</button>
          {/each}
        </div>
        <small>{bufferHint}</small>
      </div>
      {#if running}<small>Changing these restarts the sound for a second.</small>{/if}
    </section>

    <section class="card well wide in" style="--d: 0.3s">
      {#if app}
        {#each OPTIONS as [id, label, hint] (id)}
          {#if id in app}
            <div class="line"><span>{label}<small>{hint}</small></span><Switch on={app[id]} {label} onchange={(on) => setOption(id, on)} /></div>
          {/if}
        {/each}
      {/if}
      {#if hotkeys}
        <div class="line">
          <span>Show a badge on screen while muted</span>
          <Switch on={overlay} label="Show a badge on screen while muted" onchange={(on) => saveKeys($state.snapshot(hotkeys), on)} />
        </div>
      {/if}
      {#if updates !== null}
        <div class="line">
          <span>Check for updates when Cast opens<small>Asks GitHub for the newest version. It installs only when you click Update now.</small></span>
          <Switch on={updates} label="Check for updates when Cast opens" onchange={setUpdates} />
        </div>
        <div class="line">
          <span role="status">{checked || 'Look for a new version now'}</span>
          <button class="pill soft mini" disabled={checking} onclick={checkNow}>{checking ? 'Checking' : 'Check for updates'}</button>
        </div>
      {/if}
      <p class="small">Cast never uploads your voice. Scan recordings stay in memory and are deleted when you leave Scan. Styles and settings are kept in %APPDATA%\Cast.</p>
      <div class="row">
        <button class="pill soft mini" onclick={() => (reading = 'terms')}>Terms of Use</button>
        <button class="pill soft mini" onclick={() => (reading = 'privacy')}>Privacy Policy</button>
        <button class="pill soft mini" onclick={onNews}>What's new</button>
        <button class="pill soft mini" disabled={running} title={running ? 'Turn Cast off first' : localStorage.getItem('cast.opening')} onclick={onOpening}>Play the opening</button>
      </div>
    </section>
  </div>
</div>

{#if reading}<Terms read={reading} onClose={() => (reading = null)} />{/if}

<style>
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(330px, 1fr));
    gap: 14px;
  }
  .card {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-width: 0;
  }
  .card .line {
    min-height: 48px;
  }
  .wide {
    grid-column: 1 / -1;
    gap: 4px;
    padding: 14px 24px;
  }
  .wide .line {
    min-height: 58px;
  }
  .wide p {
    padding: 8px 0;
  }
  .slide {
    display: flex;
    align-items: center;
    gap: 14px;
  }
  .slide input {
    flex: 1;
  }
  .slide .num {
    min-width: 52px;
    text-align: right;
  }
</style>
