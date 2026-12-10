<script>
  let { settings = $bindable(), devices, running, monitorError } = $props();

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
