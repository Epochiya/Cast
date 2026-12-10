<script>
  import { onMount } from 'svelte';
  import * as api from './api.js';

  let { settings = $bindable(), devices, running, monitorError, presets = [] } = $props();

  // ---- Automatic presets (crates/cast-app/src/auto.rs) ----
  let profiles = $state(null);
  let autoError = $state('');
  let newExe = $state('');
  let newPreset = $state('gaming');

  async function autoCall(fn) {
    autoError = '';
    try {
      profiles = await fn();
      return true;
    } catch (e) {
      autoError = String(e);
      return false;
    }
  }

  /** A stored rule preset (built-in name or a file path) -> something readable. */
  function presetName(spec) {
    const p = presets.find((x) => x.id.toLowerCase() === spec.toLowerCase());
    if (p) return p.label;
    if (/[\\/]my-mic\.json$/i.test(spec)) return 'My mic (scanned)';
    return spec.split(/[\\/]/).pop();
  }

  async function addRule() {
    if (await autoCall(() => api.setAppRule(newExe, newPreset))) newExe = '';
  }

  const HOTKEYS = [
    { key: 'toggle_mute', label: 'Mute / unmute' },
    { key: 'push_to_talk', label: 'Push to talk (hold)', hint: 'While set, Cast Mic stays muted except while you hold it.' },
    { key: 'toggle_power', label: 'Cast on / off' },
    { key: 'cycle_preset', label: 'Next preset' },
  ];
  let hotkeys = $state(null);
  let overlay = $state(true);
  let hotkeyErrors = $state([]);
  let hotkeyNote = $state('');

  onMount(() => {
    api
      .getHotkeys()
      .then((h) => {
        hotkeys = h.hotkeys;
        overlay = h.mute_overlay;
        hotkeyErrors = h.errors;
      })
      .catch((e) => (hotkeyErrors = [String(e)]));
    autoCall(api.getProfiles);
    // Keep "Now" and "paused" current while this screen is open.
    const offs = [api.on('auto-switch', () => autoCall(api.getProfiles))];
    return () => offs.forEach((off) => off());
  });

  async function saveHotkeys() {
    hotkeyNote = '';
    try {
      const h = await api.setHotkeys($state.snapshot(hotkeys), overlay);
      hotkeys = h.hotkeys;
      overlay = h.mute_overlay;
      hotkeyErrors = h.errors;
      if (!h.errors.length) hotkeyNote = 'Saved.';
    } catch (e) {
      hotkeyErrors = [String(e)];
    }
  }

  const BUFFERS = [
    { ms: 10, label: '10 ms', hint: 'Lowest delay; may crackle on a busy PC' },
    { ms: 20, label: '20 ms', hint: 'Recommended' },
    { ms: 30, label: '30 ms', hint: 'Safer on slower PCs' },
    { ms: 40, label: '40 ms', hint: 'Most stable' },
  ];
  let bufferHint = $derived(BUFFERS.find((b) => b.ms === settings.buffer)?.hint ?? '');
</script>

<section class="settings">
  <div class="card block">
    <div class="label">Latency</div>
    <p class="muted">
      How much audio Cast keeps queued before your virtual mic. Less is snappier; more survives a busy PC.
      {running ? 'Applies next time you turn Cast on.' : ''}
    </p>
    <div class="seg" role="radiogroup" aria-label="Latency buffer">
      {#each BUFFERS as b (b.ms)}
        <button role="radio" aria-checked={settings.buffer === b.ms} class:on={settings.buffer === b.ms} onclick={() => (settings.buffer = b.ms)}>
          {b.label}
        </button>
      {/each}
    </div>
    <small class="muted">{bufferHint}</small>
  </div>

  <div class="card block">
    <div class="label">Hear yourself</div>
    <p class="muted">
      Plays your processed voice into headphones so you hear what others hear. Use headphones: on speakers
      your mic would pick it up again.
    </p>
    <label class="toggle">
      <input type="checkbox" bind:checked={settings.monitor.enabled} />
      <span>Monitor on {running ? '' : '(starts with Cast)'}</span>
    </label>
    <label class="field">
      <span>Headphones</span>
      <select bind:value={settings.monitor.device}>
        <option value="">Choose…</option>
        {#each devices.outputs as d (d.name)}
          <option value={d.name}>{d.name}</option>
        {/each}
      </select>
    </label>
    <label class="field">
      <span>Level <span class="num">{settings.monitor.level_db > 0 ? '+' : ''}{settings.monitor.level_db} dB</span></span>
      <input type="range" min="-30" max="6" step="1" bind:value={settings.monitor.level_db} />
    </label>
    {#if monitorError}
      <div class="banner" role="alert">{monitorError}</div>
    {/if}
  </div>

  <div class="card block">
    <div class="label">Hotkeys</div>
    <p class="muted">Work everywhere, even while you're in a game. Type a combination like Ctrl+Shift+M; leave empty for none.</p>
    {#if hotkeys}
      {#each HOTKEYS as h (h.key)}
        <label class="field">
          <span>{h.label}</span>
          <input class="key num" type="text" bind:value={hotkeys[h.key]} placeholder="none" spellcheck="false" />
          {#if h.hint}<small class="muted">{h.hint}</small>{/if}
        </label>
      {/each}
      <label class="toggle">
        <input type="checkbox" bind:checked={overlay} />
        <span>Show a small "Muted" badge on top of other windows while muted</span>
      </label>
      <div class="row">
        <button class="btn primary" onclick={saveHotkeys}>Save hotkeys</button>
        {#if hotkeyNote}<span class="ok">{hotkeyNote}</span>{/if}
      </div>
    {/if}
    {#each hotkeyErrors as e}
      <div class="banner" role="alert">{e}</div>
    {/each}
  </div>

  <div class="card block">
    <div class="label">Automatic presets</div>
    <p class="muted">
      Switch preset by itself: a rule's preset while that app uses Cast Mic, otherwise your mic's scanned
      profile, otherwise {profiles ? presetName(profiles.fallback) : 'the fallback preset'}. Picking a preset
      by hand pauses it until an app joins or leaves, or the mic changes.
    </p>
    {#if profiles}
      <label class="toggle">
        <input type="checkbox" checked={profiles.auto} onchange={(e) => autoCall(() => api.setAuto(e.currentTarget.checked))} />
        <span>Automatic presets on</span>
      </label>
      {#if profiles.auto && running}
        <small class="muted">
          {#if profiles.paused}
            Paused: you picked settings by hand.
          {:else if profiles.active}
            Now: {profiles.active.label} ({profiles.active.reason})
          {:else}
            Waiting for the first check…
          {/if}
        </small>
      {/if}

      <div class="sub">App rules</div>
      {#each profiles.apps as r (r.exe)}
        <div class="rule">
          <span class="num">{r.exe}</span>
          <span class="muted">{presetName(r.preset)}</span>
          <button class="btn ghost tiny" onclick={() => autoCall(() => api.removeAppRule(r.exe))} aria-label="Remove the rule for {r.exe}">Remove</button>
        </div>
      {:else}
        <small class="muted">No app rules yet.</small>
      {/each}
      <div class="rule add">
        <input class="key num" type="text" bind:value={newExe} placeholder="Discord.exe" spellcheck="false" aria-label="App exe name" />
        <select bind:value={newPreset} aria-label="Preset for this app">
          {#each presets as p (p.id)}
            <option value={p.id}>{p.label}</option>
          {/each}
        </select>
        <button class="btn" onclick={addRule} disabled={!newExe.trim()}>Add</button>
      </div>

      {#if profiles.mics.length}
        <div class="sub">Mics with a scanned profile</div>
        {#each profiles.mics as m (m.id)}
          <small class="muted">{m.name}</small>
        {/each}
      {/if}
    {/if}
    {#if autoError}
      <div class="banner" role="alert">{autoError}</div>
    {/if}
  </div>

  <div class="card block">
    <div class="label">Where things are kept</div>
    <p class="muted">
      Your scanned preset and per-mic profiles live in <span class="num">%APPDATA%\Cast</span>. Nothing leaves
      this PC: no account, no telemetry.
    </p>
  </div>
</section>

<style>
  .settings {
    flex: 1;
    overflow: auto;
    padding: 16px 20px 24px;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(340px, 1fr));
    gap: 16px;
    align-content: start;
  }
  .block {
    display: grid;
    gap: 12px;
    padding: 16px;
    align-content: start;
  }
  .muted {
    color: var(--muted);
    margin: 0;
  }
  p.muted {
    color: var(--text-2);
  }
  .field {
    display: grid;
    gap: 6px;
    color: var(--text-2);
  }
  .field span {
    display: flex;
    justify-content: space-between;
  }
  input[type='range'] {
    width: 100%;
    accent-color: var(--accent);
  }
  .key {
    height: 36px;
    padding: 0 10px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-strong);
    background: var(--surface-2);
    user-select: text;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .ok {
    color: var(--accent);
  }
  .sub {
    color: var(--text-2);
    font-weight: 600;
  }
  .rule {
    display: grid;
    grid-template-columns: 1fr auto auto;
    align-items: center;
    gap: 10px;
  }
  .rule.add {
    grid-template-columns: 1fr 130px auto;
  }
  .rule select {
    height: 36px;
  }
  .tiny {
    height: 26px;
    padding: 0 8px;
    font-size: 12px;
  }
  .toggle {
    display: flex;
    gap: 10px;
    align-items: center;
    color: var(--text-2);
  }
  .toggle input {
    accent-color: var(--accent);
    width: 16px;
    height: 16px;
  }
  .seg {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    padding: 3px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-sm);
    background: var(--surface-2);
  }
  .seg button {
    height: 30px;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--text-2);
    font-weight: 600;
  }
  .seg button.on {
    background: var(--surface-3);
    color: var(--text);
    box-shadow: inset 0 0 0 1px var(--border-strong);
  }
</style>
