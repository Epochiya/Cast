<script>
  import { onMount, tick, untrack } from 'svelte';
  import * as api from './lib/api.js';
  import { LOOKS } from './lib/presets.js';
  import { own, setOwn, isOwn } from './lib/own.svelte.js';
  import Sidebar from './lib/Sidebar.svelte';
  import Home from './lib/Home.svelte';
  import Intro from './lib/Intro.svelte';
  import Chain from './lib/Chain.svelte';
  import Scan from './lib/Scan.svelte';
  import Settings from './lib/Settings.svelte';
  import Styles from './lib/Styles.svelte';
  import Terms from './lib/Terms.svelte';
  import News from './lib/News.svelte';
  import { newSince } from './lib/markdown.js';
  import changelog from '../../CHANGELOG.md?raw';

  const DEFAULTS = {
    input: '',
    output: '',
    engine: 'dfn3',
    presetId: 'podcast',
    intensity: 'balanced',
    voices: false,
    buffer: 20,
    monitor: { enabled: false, device: '', level_db: -6 },
    custom: null, // unsaved changes to a style: presetId is then "custom"
    customBase: 'podcast', // the style they started from
  };
  const BARS = 260; // waveform history, 15 bars a second
  const SPARK = 24; // points in a tile's trend line, one a second
  const TILE_MS = 1000;

  function loadSettings() {
    try {
      const saved = JSON.parse(localStorage.getItem('cast.settings') ?? '{}');
      if (saved.presetId === 'off') delete saved.presetId; // Off used to be a preset
      return { ...DEFAULTS, ...saved, monitor: { ...DEFAULTS.monitor, ...(saved.monitor ?? {}) } };
    } catch {
      return structuredClone(DEFAULTS);
    }
  }

  let page = $state('home');
  let leaving = $state(false);
  let intro = $state(introDue());
  let covered = $state(true); // black until it's clear whether the opening plays
  let opening = $state(false); // the first-launch opening covers the window
  let openingPlay = null; // and may still be heard a moment longer
  let settings = $state(loadSettings());
  let devices = $state({ inputs: [], outputs: [], virtual_output: null });
  let presetList = $state([]);
  let running = $state(false);
  let muted = $state(false);
  // Raw mic pass-through: 'raw' = Compare raw, 'off' = the wheel's Off. The preset underneath stays.
  let bypass = $state(null);
  let pttKey = $state(null);
  let busy = $state(false);
  let info = $state(null);
  let stats = $state(null); // refreshed once a second; the meters read `wave` instead
  let sparks = $state({ in: [], out: [], noise: [], delay: [] });
  let error = $state('');
  let monitorError = $state('');
  let autoActive = $state(null); // last `auto-switch` payload while running
  let inputGone = $state(null); // name of the unplugged mic
  let profiles = $state(null);
  let update = $state(null); // a newer version, from updates.rs
  let updating = $state(null); // percent downloaded
  let news = $state(''); // "What's new", after an update
  let terms = $state(null);
  let termsError = $state('');
  let agreeing = $state(false);
  let styling = $state(false); // the styles popup is open
  let fresh = $state(false); // Chain is making a new style from the current sound (or its suggested name)

  // Drawn by canvas every frame, so plain arrays and not reactive state.
  const wave = { in: new Float32Array(BARS), out: new Float32Array(BARS), n: 0, at: 0, half: null };

  // JSON of the settings the engine has. Sending them again would count as a manual pick and pause
  // the automatic presets, so only real changes go out. null = adopt what the engine is playing.
  let sent = null;
  let startedWith = null;
  let enginePreset; // the preset in the last app-status
  let engineBypass;

  let hasMyMic = $derived(presetList.some((p) => p.id === 'my-mic'));
  let styleId = $derived(settings.presetId === 'custom' ? settings.customBase : settings.presetId);
  let params = $derived.by(() => {
    const id = settings.presetId;
    const base =
      id === 'custom' && settings.custom
        ? settings.custom
        : (presetList.find((p) => p.id === id) ?? presetList.find((p) => p.id === 'podcast'))?.params;
    return base ? { ...base, intensity: settings.intensity, voices: { enabled: settings.voices } } : null;
  });

  // A style of the user's own also has its overall strength and "Other voices", so those count too.
  let changed = $derived.by(() => {
    if (settings.presetId === 'custom') return true;
    const saved = isOwn(styleId) && presetList.find((p) => p.id === styleId)?.params;
    return !!saved && (saved.intensity !== settings.intensity || saved.voices.enabled !== settings.voices);
  });

  $effect(() => {
    try {
      localStorage.setItem('cast.settings', JSON.stringify(settings));
    } catch {
      /* storage unavailable: settings just won't persist */
    }
  });

  $effect(() => {
    if (!params) return;
    const json = JSON.stringify(params);
    if (!running || sent === null || sent === json) {
      sent = json;
      return;
    }
    sent = json;
    api.setParams(JSON.parse(json)).catch(fail);
  });

  $effect(() => {
    const on = bypass !== null;
    if (running) api.setBypass(on).catch(fail);
  });

  $effect(() => {
    const { enabled, device, level_db } = settings.monitor;
    if (!running) return;
    api
      .setMonitor(enabled && device ? device : null, Number(level_db))
      .then(() => (monitorError = ''))
      .catch((e) => (monitorError = String(e)));
  });

  // Devices, engine and buffer are fixed while the engine runs: a change restarts it.
  let hardware = $derived(JSON.stringify([settings.input, settings.output, settings.engine, settings.buffer]));
  $effect(() => {
    if (running && !busy && startedWith && startedWith !== hardware) turnOn();
  });

  function fail(e) {
    error = String(e);
  }

  function introDue() {
    // Once a day, not every time the window comes back from the tray.
    const last = Number(localStorage.getItem('cast.intro') ?? 0);
    localStorage.setItem('cast.intro', String(Date.now()));
    return Date.now() - last > 12 * 3600e3;
  }

  function replayIntro() {
    page = 'home';
    intro = false;
    requestAnimationFrame(() => (intro = true));
  }

  function go(next) {
    if (next === page || leaving) return;
    intro = false;
    if (page === 'chain') fresh = false;
    leaving = true;
    const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
    setTimeout(() => {
      page = next;
      leaving = false;
    }, still ? 0 : 160);
  }

  function pick(id) {
    if (id === 'my-mic' && !hasMyMic) return go('scan');
    bypass = id === 'off' ? 'off' : null;
    if (id !== 'off') adopt(id);
    if (muted) toggleMute();
  }

  /** Makes a style the current one; the user's own bring their overall strength and "Other voices". */
  function adopt(id) {
    settings.presetId = id;
    settings.custom = null;
    fresh = false;
    const p = isOwn(id) && presetList.find((x) => x.id === id)?.params;
    if (p) {
      settings.intensity = p.intensity;
      settings.voices = p.voices.enabled;
    }
  }

  /** Saves the current sound; id null = as a new style. */
  async function saveStyle(style) {
    const saved = await api.saveStyle({ ...style, params: $state.snapshot(params) });
    setOwn(saved.styles);
    presetList = await api.presets();
    adopt(saved.id);
    if (!own.wheel.includes(saved.id)) styling = true; // the wheel is full: show where it went
  }

  /** New and edited styles are both made on the Chain screen. */
  function newStyle() {
    styling = false;
    go('chain');
    fresh = true;
  }
  function editStyle(id) {
    styling = false;
    if (id !== styleId) adopt(id); // not pick(): that would also unmute
    go('chain');
  }

  /** Save on Home: into the user's own style, or as a new one, which needs a name first. */
  function saveChanges() {
    const s = own.styles.find((x) => x.id === styleId);
    if (s) saveStyle($state.snapshot(s)).catch(fail);
    else newStyle();
  }

  async function deleteStyle(id) {
    setOwn(await api.deleteStyle(id));
    presetList = await api.presets();
    if (styleId === id) adopt(own.wheel.find((w) => presetList.some((p) => p.id === w)) ?? 'podcast');
    refreshProfiles().catch(() => {});
  }

  /** "Custom" used to be a single slot next to the presets: keep it as a style. */
  async function keepCustom() {
    const { custom, presetId, intensity, voices } = $state.snapshot(settings);
    if (custom && !settings.ownStyles) {
      const saved = await api.saveStyle({ name: 'My custom', icon: 'wave', params: { ...custom, intensity, voices: { enabled: voices } } });
      setOwn(saved.styles);
      presetList = await api.presets();
      settings.custom = null;
      if (presetId === 'custom') settings.presetId = saved.id;
    }
    settings.ownStyles = true;
  }

  /** Plays the opening if it hasn't been seen (or `again`), never while the mic is in use. */
  async function openUp(again = false) {
    const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
    const before = innerHeight;
    covered = true;
    if (document.hidden || !(await api.beginOpening(again, !calm).catch(() => false))) {
      covered = false;
      return;
    }
    // Full screen first, so nothing moves once the picture is there.
    for (let i = 0; i < 20 && !calm && innerHeight === before; i++) await new Promise((r) => setTimeout(r, 25));
    page = 'home';
    intro = false;
    opening = true;
    covered = false;
    document.querySelector('main').scrollTop = 0;
  }
  function openingEnded() {
    opening = false;
    tick().then(() => document.querySelector('.wheel .center')?.focus({ preventScroll: true }));
  }

  /** After an update: what changed since the version this PC last ran. Someone new gets the opening instead. */
  async function showNews(newHere) {
    try {
      const { current, seen } = await api.versions();
      if (seen === current) return;
      if (!newHere) news = newSince(changelog, current, seen ?? null).map((e) => e.text).join('\n\n');
      if (!news) await api.versionSeen();
    } catch {} // only news: never in the way
  }
  function newsRead() {
    news = '';
    api.versionSeen().catch(() => {});
  }

  const lookForUpdate = () =>
    api
      .checkForUpdate()
      .then((u) => (update = u.url ? u : null))
      .catch(() => {}); // offline or turned off: nothing to tell
  async function installUpdate() {
    updating = 0;
    try {
      await api.installUpdate(); // Cast quits here and comes back updated
    } catch (e) {
      updating = null;
      fail(e);
    }
  }

  async function agree() {
    agreeing = true;
    termsError = '';
    try {
      await api.acceptTerms(terms.version);
      await openUp();
      terms.accepted = true;
      lookForUpdate();
      showNews(!terms.updated);
    } catch (e) {
      termsError = String(e);
    } finally {
      agreeing = false;
    }
  }

  /** Edits start from what is playing now and stay unsaved until the user saves the style. */
  function editChain(changes) {
    for (const [path, value] of Object.entries(changes)) {
      if (path === 'voices.enabled') {
        settings.voices = value;
        continue;
      }
      if (settings.presetId !== 'custom' || !settings.custom) {
        settings.customBase = settings.presetId;
        settings.custom = $state.snapshot(params);
        settings.presetId = 'custom';
      }
      const keys = path.split('.');
      let o = settings.custom;
      for (const k of keys.slice(0, -1)) o = o[k] ??= {};
      o[keys.at(-1)] = value;
    }
  }

  function undoChanges() {
    const back = styleId;
    if (!isOwn(back)) settings.voices = false;
    adopt(back);
  }

  // Windows renumbers a USB mic that moves to another port: "Microphone (7- X)" -> "Microphone (8- X)".
  function sameDevice(saved, list) {
    if (!saved || list.some((d) => d.name === saved)) return saved;
    const bare = (n) => n.replace(/^([^(]*\()?\d+- /, '$1').toLowerCase();
    return list.find((d) => bare(d.name) === bare(saved))?.name ?? saved;
  }

  let cable = $state(''); // the VB-CABLE setup: '', 'busy' or 'done'
  async function installCable() {
    cable = 'busy';
    error = '';
    try {
      await api.installCable();
      cable = 'done';
      await refresh();
    } catch (e) {
      cable = '';
      fail(e);
    }
  }

  async function refresh() {
    try {
      let mine;
      [devices, presetList, mine] = await Promise.all([api.listDevices(), api.presets(), api.getStyles()]);
      setOwn(mine);
      await keepCustom();
      const known = (id) => presetList.some((p) => p.id === id);
      if (settings.presetId !== 'custom' && !known(settings.presetId)) settings.presetId = 'podcast';
      if (!known(settings.customBase)) settings.customBase = 'podcast';
      settings.input = sameDevice(settings.input, devices.inputs);
      settings.output = sameDevice(settings.output, devices.outputs);
      settings.monitor.device = sameDevice(settings.monitor.device, devices.outputs);
    } catch (e) {
      fail(e);
    }
  }

  const refreshProfiles = () => api.getProfiles().then((p) => (profiles = p));

  function clearLive() {
    info = null;
    stats = null;
    autoActive = null;
    inputGone = null;
    startedWith = null;
    sparks = { in: [], out: [], noise: [], delay: [] };
    wave.in.fill(0);
    wave.out.fill(0);
  }

  /** The tray and global hotkeys can turn Cast on/off, mute it and change preset: follow them. */
  function applyStatus(s) {
    if (!s) return;
    if (running && !s.running) clearLive();
    if (!running && s.running) sent = null;
    running = s.running;
    muted = s.muted;
    pttKey = s.push_to_talk ?? null;
    if (s.running) startedWith ??= hardware; // started from the tray or at launch
    if (s.bypassed !== undefined && (engineBypass === undefined ? s.running : s.bypassed !== engineBypass)) {
      bypass = s.bypassed ? (bypass ?? 'off') : null;
    }
    engineBypass = s.bypassed;
    // Only when the engine side changed it: a status sent for another reason still carries the old
    // preset, and must not undo a pick made here a moment ago.
    const switched = enginePreset === undefined ? s.running : s.preset !== enginePreset;
    enginePreset = s.preset;
    if (switched && s.preset && s.preset !== settings.presetId && s.preset !== 'off' && (LOOKS[s.preset] || isOwn(s.preset))) {
      sent = null;
      adopt(s.preset);
    }
  }

  // While an app has its own style, the user's own sound waits here (also if Cast is closed meanwhile).
  function mySound() {
    const { presetId, custom, customBase, intensity, voices } = $state.snapshot(settings);
    return { presetId, custom, customBase, intensity, voices };
  }
  function comeBack() {
    if (!settings.home) return;
    Object.assign(settings, settings.home, { home: null });
    sent = null; // the engine has it already
    tick().then(() => params && (sent = JSON.stringify(params)));
  }

  const toggleMute = () => api.setMuted(!muted).catch(fail);

  async function turnOn() {
    if (!params) return;
    error = '';
    busy = true;
    const key = hardware;
    try {
      await openingPlay?.quiet(); // its last notes must not go into the mic
      const p = $state.snapshot(params);
      sent = JSON.stringify(p);
      info = await api.start({
        input: settings.input || null,
        output: settings.output || null,
        engine: settings.engine,
        params: p,
        buffer: settings.buffer,
      });
      running = true;
      if (bypass) await api.setBypass(true);
    } catch (e) {
      fail(e);
      running = false;
      clearLive();
    } finally {
      startedWith = key; // even after a failure, so a bad device isn't retried in a loop
      busy = false;
    }
  }

  async function toggle() {
    if (!running) return turnOn();
    error = '';
    busy = true;
    try {
      await api.stop();
      running = false;
      clearLive();
    } catch (e) {
      fail(e);
    } finally {
      busy = false;
    }
  }

  function toggleHear() {
    const m = settings.monitor;
    if (!m.enabled && !m.device) {
      const ear = devices.outputs.find((d) => /head|ear|buds/i.test(d.name) && d.name !== devices.virtual_output);
      if (!ear) {
        error = 'Choose your headphones under "Hear yourself through" first. On speakers the mic would pick you up again.';
        return go('settings');
      }
      m.device = ear.name;
    }
    m.enabled = !m.enabled;
  }

  /** Saves the style chosen after a scan and turns Cast on with it. */
  async function saveScan(style, report) {
    const saved = await api.saveStyle({ id: null, ...style }); // first: the name may be taken
    setOwn(saved.styles);
    try {
      const note = await api.saveMyMic($state.snapshot(report.params), settings.input || null);
      if (note) error = note;
    } catch (e) {
      fail(e);
    }
    presetList = await api.presets();
    bypass = null;
    adopt(saved.id);
    if (!own.wheel.includes(saved.id)) styling = true; // the wheel is full: show where it went
    if (!running) await turnOn();
  }

  /** Takes a style from the scan to Chain, unsaved. */
  function tuneScan(name, p) {
    settings.customBase = styleId;
    settings.custom = p;
    settings.presetId = 'custom';
    settings.intensity = p.intensity;
    settings.voices = p.voices.enabled;
    bypass = null;
    go('chain');
    fresh = name;
  }

  // The scan needs the mic to itself. Turn Cast back on afterwards, or people would think they are heard.
  let paused = $state(false);
  async function pauseForScan() {
    await toggle();
    paused = true;
  }
  $effect(() => {
    if (!paused) return;
    if (running) paused = false;
    else if (page !== 'scan') {
      paused = false;
      untrack(turnOn);
    }
  });

  let peak = -120;
  const unit = (db) => Math.max(0, Math.min(1, (db + 60) / 60));

  function onStats(s) {
    const now = performance.now();
    const a = unit(s.in_db);
    const b = unit(s.out_db);
    if (wave.half) {
      const i = wave.n % BARS;
      wave.in[i] = Math.max(a, wave.half[0]);
      wave.out[i] = Math.max(b, wave.half[1]);
      wave.n++;
      wave.at = now;
      wave.half = null;
    } else {
      wave.half = [a, b];
    }
    peak = Math.max(peak, s.in_db);
    if (stats && now - stats.at < TILE_MS) return;
    stats = { ...s, in_db: peak, at: now };
    const push = (list, v) => (v == null ? list : [...list.slice(1 - SPARK), v]);
    sparks = {
      in: push(sparks.in, peak),
      out: push(sparks.out, s.lufs),
      noise: push(sparks.noise, s.noise_out_db),
      delay: push(sparks.delay, s.latency_ms),
    };
    peak = -120;
  }

  onMount(() => {
    api
      .getTerms()
      .then(async (t) => {
        if (t.accepted) {
          lookForUpdate();
          await openUp();
          showNews(false);
        }
        else covered = !t.updated; // someone new: terms, opening, and only then Home
        terms = t;
      })
      .catch((e) => {
        covered = false;
        fail(e);
      });
    refresh()
      .then(refreshProfiles)
      .then(() => {
        // The window was closed when an app got its own style, or when it left.
        if (profiles.active) settings.home ??= mySound();
        else comeBack();
      })
      .then(api.appStatus)
      .then(applyStatus)
      .catch(() => {});
    refreshProfiles().catch(() => {});
    const offs = [
      api.on('stats', onStats),
      api.on('app-status', applyStatus),
      api.on('engine-error', fail),
      api.on('update-progress', (p) => (updating = p)),
      api.on('auto-switch', (a) => {
        autoActive = a?.source === 'app' ? a : null;
        if (autoActive) settings.home ??= mySound(); // comes just before the switch
        else if (a) comeBack();
        else settings.home = null; // picked by hand meanwhile: that stays
        refreshProfiles().catch(() => {});
      }),
      api.on('input-gone', (i) => (inputGone = i.name)),
      api.on('input-back', () => (inputGone = null)),
      api.on('input-changed', ({ name }) => {
        inputGone = null; // Cast moved to another mic by itself
        if (info) info = { ...info, input: name };
      }),
    ];
    return () => offs.forEach((off) => off());
  });

  // Cast's voice goes to a real device, where other apps can't pick it up.
  const virtual = (name) => /cable|virtual|voicemeeter|vb-audio/i.test(name);
  let noCable = $derived(devices.outputs.length > 0 && !devices.virtual_output && !virtual(settings.output));
  let wrongOutput = $derived(devices.virtual_output && settings.output && !virtual(settings.output));
</script>

<div class="splash" aria-hidden="true">
  <svg width="54" height="54" viewBox="0 0 24 24" fill="none" stroke="#a56bff" stroke-width="2" stroke-linecap="round">
    <path d="M4 10v4M8 6v12M12 3v18M16 7v10M20 10v4" />
  </svg>
  <span>CAST</span>
</div>

<div class="room" inert={opening} class:iris={intro} style:--b={intro ? '1.15s' : '0s'}>
  <div class="layout">
    <Sidebar {page} {running} {muted} bypass={!!bypass} {busy} {info} onNav={go} onToggle={toggle} onLogo={replayIntro} />

    <main class="glass fade" style="--d: 0.2s">
      <div class="view" class:leaving>
        {#if error}
          <div class="notice bad" role="alert">
            <span>{error}</span>
            <button class="pill mini soft" onclick={() => (error = '')}>Dismiss</button>
          </div>
        {/if}
        {#if running && inputGone}
          <div class="notice bad" role="alert">
            <span>{inputGone} was unplugged. Plug it back in, or pick another microphone in Settings.</span>
          </div>
        {/if}
        {#if noCable && page === 'home'}
          <div class="notice">
            {#if cable === 'done'}
              <span>If you clicked Install Driver, restart your PC. After that, Cast finds VB-CABLE by itself.</span>
              <button class="pill mini soft" onclick={refresh}>Check again</button>
            {:else}
              <span>
                Apps can't hear Cast yet: it needs VB-CABLE by VB-Audio (vb-cable.com). It is donationware, and all participations are welcome.
                {cable === 'busy' ? 'Approve the Windows prompt, then click Install Driver in their setup.' : 'Cast gets it from their site and opens their setup.'}
              </span>
              <button class="pill mini soft" disabled={cable === 'busy'} onclick={installCable}>{cable === 'busy' ? 'Setup is open' : 'Install VB-CABLE'}</button>
            {/if}
          </div>
        {/if}
        {#if wrongOutput && page === 'home'}
          <div class="notice">
            <span>Other apps can't hear Cast: it is playing to {settings.output}.</span>
            <button class="pill mini soft" onclick={() => (settings.output = '')}>Send it to VB-CABLE</button>
          </div>
        {/if}
        {#if running && stats?.fell_back}
          <div class="notice"><span>Your PC couldn't keep up, so Cast switched to its lightest noise removal. A larger delay in Settings can help.</span></div>
        {/if}
        {#if autoActive?.warning}
          <div class="notice"><span>{autoActive.warning}</span></div>
        {/if}
        {#if update}
          <div class="notice info">
            {#if updating !== null}
              <span role="status">{updating < 100 ? `Downloading Cast ${update.latest}: ${updating}%` : 'Opening the update. Cast will be right back.'}</span>
            {:else if update.can_install}
              <span>Cast {update.latest} is out. You have {update.current}. Updating closes Cast for a moment, so not in the middle of a call.</span>
              <button class="pill mini white" onclick={installUpdate}>Update now</button>
              <button class="pill mini soft" onclick={() => (update = null)}>Later</button>
            {:else}
              <span>Cast {update.latest} is out. You have {update.current}. Get it at <b>{update.url}</b></span>
              <button class="pill mini soft" onclick={() => (update = null)}>Later</button>
            {/if}
          </div>
        {/if}

        {#if page === 'home'}
          <Home
            bind:settings
            bind:bypass
            {running}
            {muted}
            {busy}
            {stats}
            {sparks}
            {wave}
            {pttKey}
            {hasMyMic}
            {styleId}
            {changed}
            {presetList}
            {profiles}
            {autoActive}
            onStyles={() => (styling = true)}
            onNew={newStyle}
            onEditStyle={() => editStyle(styleId)}
            onSave={saveChanges}
            onUndo={undoChanges}
            onToggle={toggle}
            onMute={toggleMute}
            onHear={toggleHear}
            onPick={pick}
            {params}
            onEdit={editChain}
            onScan={() => go('scan')}
            onProfiles={(p) => (profiles = p)}
            onError={fail}
          />
        {:else if page === 'chain'}
          <Chain
            {params}
            {styleId}
            {changed}
            {fresh}
            bypass={!!bypass}
            onEdit={editChain}
            onSave={saveStyle}
            onUndo={undoChanges}
            onNew={() => (fresh = true)}
          />
        {:else if page === 'scan'}
          <Scan
            input={settings.input || null}
            base={$state.snapshot(params)}
            {running}
            output={settings.monitor.device || null}
            onStopEngine={pauseForScan}
            onSave={saveScan}
            onTune={tuneScan}
            onHome={() => go('home')}
          />
        {:else}
          <Settings
            bind:settings
            {devices}
            {running}
            {monitorError}
            onRefresh={refresh}
            onOpening={() => openUp(true)}
            onNews={async () => (news = newSince(changelog, (await api.versions()).current).map((e) => e.text).join('\n\n'))}
            onUpdate={(u) => {
              update = u;
              if (u) document.querySelector('main').scrollTop = 0; // where the notice is
            }}
          />
        {/if}
      </div>
    </main>
  </div>
</div>

{#if covered}<div class="cover"></div>{/if}
{#if opening}
  <Intro
    onReady={(p) => (openingPlay = p)}
    onEnd={openingEnded}
    onQuiet={() => {
      openingPlay = null;
      return api.endOpening().catch(fail);
    }}
  />
{/if}

{#if terms && !terms.accepted}
  <Terms updated={terms.updated} busy={agreeing} error={termsError} onAgree={agree} onQuit={() => api.quitApp().catch(fail)} />
{:else if news && !opening && !covered}
  <News text={news} onClose={newsRead} />
{:else if styling}
  <Styles
    {presetList}
    {hasMyMic}
    {profiles}
    onWheel={async (ids) => setOwn(await api.setWheel(ids))}
    onNew={newStyle}
    onEdit={editStyle}
    onDelete={deleteStyle}
    onScan={() => {
      styling = false;
      go('scan');
    }}
    onClose={() => (styling = false)}
  />
{/if}

<style>
  .cover {
    position: fixed;
    inset: 0;
    z-index: 49;
    background: #040108;
  }
  .splash {
    position: fixed;
    left: 0;
    right: 0;
    top: min(46vh, 390px);
    transform: translateY(-50%);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 14px;
  }
  .splash span {
    padding-left: 0.32em;
    font-size: 22px;
    font-weight: 600;
    letter-spacing: 0.32em;
  }
  .room {
    position: relative;
    height: 100%;
    background: #0b0712 url('./assets/room.svg') center / cover fixed;
  }
  .layout {
    display: flex;
    gap: 14px;
    height: 100%;
    max-width: 1560px;
    margin: 0 auto;
    padding: 20px;
  }
  main {
    --tint: rgba(46, 28, 76, 0.5);
    flex: 1;
    min-width: 0;
    overflow: hidden auto;
    padding: 24px;
    border-radius: 30px;
    scrollbar-width: thin;
    scrollbar-color: rgba(255, 255, 255, 0.25) transparent;
  }
  .view {
    min-height: 100%;
    display: flex;
    flex-direction: column;
    gap: 14px;
    transition: opacity 0.16s, filter 0.16s;
  }
  .view.leaving {
    opacity: 0;
    filter: blur(14px);
  }
</style>
