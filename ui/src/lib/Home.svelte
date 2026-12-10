<script>
  import Meters from './Meters.svelte';

  let {
    settings = $bindable(),
    devices,
    presets,
    running,
    busy,
    info,
    stats,
    error,
    history,
    onToggle,
    onScan,
    onRefresh,
  } = $props();

  const ENGINES = [
    { id: 'dfn3', label: 'Best quality', hint: 'DeepFilterNet 3 · 30 ms' },
    { id: 'dfn3-ll', label: 'Low latency', hint: 'DeepFilterNet 3 LL · 10 ms, more CPU' },
    { id: 'rnnoise', label: 'Lightest', hint: 'RNNoise · 10 ms' },
    { id: 'off', label: 'Off', hint: 'No noise removal' },
  ];
  const INTENSITIES = [
    { id: 'subtle', label: 'Subtle' },
    { id: 'balanced', label: 'Balanced' },
    { id: 'broadcast', label: 'Broadcast' },
  ];

  let noCable = $derived(!devices.virtual_output && !settings.output);
  let engineHint = $derived(ENGINES.find((e) => e.id === settings.engine)?.hint ?? '');
  let lufs = $derived(stats ? Math.round(stats.lufs) : null);
</script>

<header>
  <div class="brand">
    <span class="dot" class:live={running}></span>
    <span class="word">Cast</span>
  </div>
  <div class="badges" aria-live="polite">
    {#if running && stats}
      <span class="badge"><span class="label">Latency</span><span class="num">{Math.round(stats.latency_ms)} ms</span></span>
      <span class="badge"><span class="label">AI CPU</span><span class="num">{stats.ai_cpu_pct.toFixed(0)}%</span></span>
      <span class="badge" class:warn={stats.fell_back}>
        <span class="label">Engine</span><span class="num">{stats.engine}{stats.fell_back ? ' (fallback)' : ''}</span>
      </span>
      {#if stats.dropouts > 0}
        <span class="badge warn"><span class="label">Dropouts</span><span class="num">{stats.dropouts}</span></span>
      {/if}
    {:else}
      <span class="badge idle">Off</span>
    {/if}
  </div>
</header>

<div class="layout">
  <section class="stage card">
    <div class="power-wrap">
      <button
        class="power"
        class:on={running}
        onclick={onToggle}
        disabled={busy}
        aria-pressed={running}
        aria-label={running ? 'Turn Cast off' : 'Turn Cast on'}
      >
        <svg viewBox="0 0 24 24" width="40" height="40" aria-hidden="true">
          <path d="M12 3v8" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" />
          <path d="M6.3 6.8a8 8 0 1 0 11.4 0" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" />
        </svg>
      </button>
      <div class="status">
        <div class="headline">{running ? 'Cast is live' : busy ? 'Starting…' : 'Cast is off'}</div>
        <div class="sub">
          {#if running && info}
            {info.input} → {info.output}
          {:else}
            Turn on to clean up your mic
          {/if}
        </div>
      </div>
      <div class="loudness">
        <span class="label">Loudness</span>
        <span class="big num">{lufs ?? '–'}</span>
        <span class="unit">LUFS</span>
      </div>
    </div>

    <Meters {history} {running} />

    <div class="dynamics">
      <div><span class="label">Compressor</span><span class="num">{stats ? `−${stats.compressor_gr.toFixed(1)}` : '–'} dB</span></div>
      <div><span class="label">Limiter</span><span class="num">{stats ? `−${stats.limiter_gr.toFixed(1)}` : '–'} dB</span></div>
      <div><span class="label">Auto gain</span><span class="num">{stats ? `${stats.agc_db >= 0 ? '+' : ''}${stats.agc_db.toFixed(1)}` : '–'} dB</span></div>
    </div>

    {#if error}
      <div class="banner" role="alert">{error}</div>
    {/if}
    {#if noCable}
      <div class="banner warn">
        VB-CABLE isn't installed, so apps can't pick Cast as a mic yet. To hear Cast now, choose your
        headphones as the output (not speakers: you'd get feedback).
      </div>
    {/if}
  </section>

  <aside class="panel">
    <div class="card block">
      <div class="label">Sound</div>
      <label class="field">
        <span>Preset</span>
        <select bind:value={settings.presetId}>
          {#each presets as p (p.id)}
            <option value={p.id}>{p.label}</option>
          {/each}
        </select>
      </label>
      <div class="field">
        <span>Intensity</span>
        <div class="seg" role="radiogroup" aria-label="Intensity">
          {#each INTENSITIES as i (i.id)}
            <button
              role="radio"
              aria-checked={settings.intensity === i.id}
              class:on={settings.intensity === i.id}
              onclick={() => (settings.intensity = i.id)}>{i.label}</button
            >
          {/each}
        </div>
      </div>
      <label class="field">
        <span>Noise removal</span>
        <select bind:value={settings.engine} disabled={running}>
          {#each ENGINES as e (e.id)}
            <option value={e.id}>{e.label}</option>
          {/each}
        </select>
        <small>{engineHint}{running ? ' · turn off to change' : ''}</small>
      </label>
      <label class="toggle">
        <input type="checkbox" bind:checked={settings.voices} />
        <span>
          Remove other voices
          <small>Turns down people talking near you. Adds 13 ms; your voice above 8 kHz follows it.</small>
        </span>
      </label>
      <button class="btn primary scan" onclick={onScan}>Scan my mic</button>
    </div>

    <div class="card block">
      <div class="label row">
        Devices
        <button class="btn ghost tiny" onclick={onRefresh} aria-label="Refresh device list">Refresh</button>
      </div>
      <label class="field">
        <span>Microphone</span>
        <select bind:value={settings.input} disabled={running}>
          <option value="">Windows default</option>
          {#each devices.inputs as d (d.name)}
            <option value={d.name}>{d.name}{d.supports_48k ? '' : ' (no 48 kHz)'}</option>
          {/each}
        </select>
      </label>
      <label class="field">
        <span>Send to</span>
        <select bind:value={settings.output} disabled={running}>
          <option value="">{devices.virtual_output ? `Cast Mic (${devices.virtual_output})` : 'Virtual cable (not installed)'}</option>
          {#each devices.outputs as d (d.name)}
            <option value={d.name}>{d.name}</option>
          {/each}
        </select>
        <small>In Discord or OBS, pick “CABLE Output” as the microphone.</small>
      </label>
    </div>
  </aside>
</div>

<style>
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 20px;
    border-bottom: 1px solid var(--border);
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .word {
    font-size: 18px;
    font-weight: 700;
    letter-spacing: -0.01em;
  }
  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: var(--border-strong);
    transition: background var(--t) var(--ease), box-shadow var(--t) var(--ease);
  }
  .dot.live {
    background: var(--accent);
    box-shadow: 0 0 0 4px var(--accent-soft);
  }
  .badges {
    display: flex;
    gap: 8px;
  }
  .badge {
    display: inline-flex;
    align-items: baseline;
    gap: 8px;
    padding: 6px 10px;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--surface);
    font-size: 13px;
  }
  .badge.idle {
    color: var(--muted);
  }
  .badge.warn {
    border-color: rgba(251, 191, 36, 0.4);
    color: var(--warn);
  }
  .layout {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: 1fr 300px;
    gap: 16px;
    padding: 16px 20px 20px;
  }
  .stage {
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 20px;
    min-width: 0;
  }
  .power-wrap {
    display: flex;
    align-items: center;
    gap: 18px;
  }
  .power {
    flex: none;
    width: 92px;
    height: 92px;
    border-radius: 50%;
    border: 1px solid var(--border-strong);
    background: var(--surface-2);
    color: var(--muted);
    display: grid;
    place-items: center;
    transition: background var(--t) var(--ease), color var(--t) var(--ease), box-shadow var(--t) var(--ease), transform var(--t) var(--ease);
  }
  .power:hover {
    color: var(--text);
  }
  .power:active {
    transform: scale(0.97);
  }
  .power.on {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--accent-ink);
    box-shadow: 0 0 0 8px var(--accent-soft);
  }
  .status {
    flex: 1;
    min-width: 0;
  }
  .headline {
    font-size: 22px;
    font-weight: 700;
    letter-spacing: -0.01em;
  }
  .sub {
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .loudness {
    display: grid;
    justify-items: end;
    line-height: 1.1;
  }
  .big {
    font-size: 40px;
    font-weight: 600;
  }
  .unit {
    color: var(--muted);
    font-size: 12px;
  }
  .dynamics {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 10px;
  }
  .dynamics > div {
    display: grid;
    gap: 2px;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--surface-2);
  }
  .dynamics .num {
    font-size: 16px;
  }
  .panel {
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-height: 0;
    overflow: auto;
  }
  .block {
    display: grid;
    gap: 14px;
    padding: 16px;
  }
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .field {
    display: grid;
    gap: 6px;
    color: var(--text-2);
  }
  .field small {
    color: var(--muted);
    font-size: 12px;
  }
  .seg {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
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
    transition: background var(--t) var(--ease), color var(--t) var(--ease);
  }
  .seg button.on {
    background: var(--surface-3);
    color: var(--text);
    box-shadow: inset 0 0 0 1px var(--border-strong);
  }
  .scan {
    width: 100%;
  }
  .toggle {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    color: var(--text-2);
    cursor: pointer;
  }
  .toggle input {
    margin-top: 3px;
    accent-color: var(--accent);
    width: 16px;
    height: 16px;
  }
  .toggle small {
    display: block;
    color: var(--muted);
    font-size: 12px;
  }
  .tiny {
    height: 26px;
    padding: 0 8px;
    font-size: 12px;
  }
  @media (max-width: 860px) {
    .layout {
      grid-template-columns: 1fr;
      overflow: auto;
    }
  }
</style>
