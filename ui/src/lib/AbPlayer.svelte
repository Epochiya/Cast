<script>
  // A/B: hear the scan raw or through Cast, flipping at the same spot, levels matched.
  import { onMount } from 'svelte';
  import * as api from './api.js';

  let state = $state({ loading: false, playing: false, processed: true, position: 0, duration: 0, error: null });
  let side = $state('cast'); // 'raw' | 'cast'

  onMount(() => {
    const off = api.on('preview', (s) => (state = s));
    return () => {
      off();
      api.previewStop().catch(() => {});
    };
  });

  function play() {
    api.previewPlay(side === 'cast').catch((e) => (state = { ...state, error: String(e) }));
  }

  function choose(s) {
    side = s;
    if (state.playing) play(); // flips at the same position
  }

  function stop() {
    api.previewStop().catch(() => {});
  }

  let progress = $derived(state.duration > 0 ? Math.min(1, state.position / state.duration) : 0);
</script>

<div class="ab card">
  <div class="head">
    <div>
      <div class="label">Hear the difference</div>
      <div class="hint">Your scan, played on your default speakers or headphones. Levels are matched.</div>
    </div>
    <div class="seg" role="radiogroup" aria-label="Which version">
      <button role="radio" aria-checked={side === 'raw'} class:on={side === 'raw'} onclick={() => choose('raw')}>Raw</button>
      <button role="radio" aria-checked={side === 'cast'} class:on={side === 'cast'} onclick={() => choose('cast')}>Cast</button>
    </div>
  </div>
  <div class="row">
    {#if state.playing}
      <button class="btn" onclick={stop} aria-label="Stop">Stop</button>
    {:else}
      <button class="btn primary" onclick={play} disabled={state.loading} aria-label="Play">
        {state.loading ? 'Preparing…' : 'Play'}
      </button>
    {/if}
    <div class="bar" aria-hidden="true"><div class="fill" style:width="{progress * 100}%"></div></div>
    <span class="num time">{state.position.toFixed(1)} / {state.duration ? state.duration.toFixed(1) : '–'} s</span>
  </div>
  {#if state.error}
    <div class="banner" role="alert">{state.error}</div>
  {/if}
</div>

<style>
  .ab {
    display: grid;
    gap: 12px;
    padding: 16px;
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 16px;
  }
  .hint {
    color: var(--muted);
    font-size: 12.5px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .row .btn {
    min-width: 96px;
  }
  .bar {
    flex: 1;
    height: 6px;
    border-radius: 3px;
    background: var(--surface-3);
    overflow: hidden;
  }
  .fill {
    height: 100%;
    background: var(--accent);
    transition: width 100ms linear;
  }
  .time {
    color: var(--text-2);
    font-size: 12.5px;
    min-width: 90px;
    text-align: right;
  }
  .seg {
    display: grid;
    grid-template-columns: 1fr 1fr;
    padding: 3px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-sm);
    background: var(--surface-2);
    min-width: 160px;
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
    background: var(--accent);
    color: var(--accent-ink);
  }
</style>
