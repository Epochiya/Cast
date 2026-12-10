<script>
  let { screen, onNav, running, stats } = $props();
  const TABS = [
    { id: 'home', label: 'Home' },
    { id: 'chain', label: 'Chain' },
    { id: 'settings', label: 'Settings' },
  ];
</script>

<header>
  <div class="brand">
    <span class="dot" class:live={running}></span>
    <span class="word">Cast</span>
  </div>
  <nav aria-label="Screens">
    {#each TABS as t (t.id)}
      <button class:on={screen === t.id} aria-current={screen === t.id ? 'page' : undefined} onclick={() => onNav(t.id)}>
        {t.label}
      </button>
    {/each}
  </nav>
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

<style>
  header {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    align-items: center;
    gap: 16px;
    padding: 12px 20px;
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
  nav {
    display: flex;
    gap: 4px;
    padding: 3px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--surface);
  }
  nav button {
    height: 30px;
    padding: 0 14px;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--text-2);
    font-weight: 600;
    transition: background var(--t) var(--ease), color var(--t) var(--ease);
  }
  nav button:hover {
    color: var(--text);
  }
  nav button.on {
    background: var(--surface-3);
    color: var(--text);
    box-shadow: inset 0 0 0 1px var(--border-strong);
  }
  .badges {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    flex-wrap: wrap;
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
</style>
