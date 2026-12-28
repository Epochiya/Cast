<script>
  import { onMount } from 'svelte';
  import * as api from './api.js';
  import Switch from './Switch.svelte';

  let { page, running, muted, bypass, busy, info, onNav, onToggle, onLogo } = $props();
  const NAV = [
    ['home', 'Home', 'M4 11l8-7 8 7v9h-5v-6H9v6H4z'],
    ['chain', 'Chain', 'M5 4v16M12 4v16M19 4v16M3 9h4M10 15h4M17 8h4'],
    ['scan', 'Scan', 'M4 8V4h4M16 4h4v4M20 16v4h-4M8 20H4v-4M8 12h1l1.5-4 3 8 1.5-4h1'],
    ['settings', 'Settings', 'M4 7h9M17 7h3M4 17h3M11 17h9M15 5v4M9 15v4'],
  ];
  let meter;
  let state = $derived(
    busy ? 'Starting' : !running ? 'Off' : muted ? 'Muted' : bypass ? 'Raw mic' : 'Live',
  );

  onMount(() =>
    api.on('stats', (s) => {
      const level = s.muted ? 0 : Math.max(0, Math.min(1, (s.out_db + 60) / 60));
      if (meter) meter.style.transform = `scaleX(${level.toFixed(3)})`;
    }),
  );
  $effect(() => {
    if (!running && meter) meter.style.transform = 'scaleX(0)';
  });
</script>

<aside class="glass fade" style="--d: 0.1s">
  <button class="logo" onclick={onLogo} aria-label="Cast, replay the intro">
    <span class="mark">
      <svg aria-hidden="true" width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M4 10v4M8 6v12M12 3v18M16 7v10M20 10v4" /></svg>
    </span>
    Cast
  </button>
  <nav aria-label="Main">
    {#each NAV as [id, label, icon], i (id)}
      <button class="in" class:on={page === id} aria-current={page === id ? 'page' : undefined} style:--d="{0.3 + i * 0.07}s" onclick={() => onNav(id)}>
        <svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d={icon} /></svg>
        {label}
      </button>
    {/each}
  </nav>
  <div class="live">
    <div class="state">
      <span class="dot" class:good={running && !muted && !bypass} class:bad={running && muted}></span>
      <span aria-live="polite">{state}</span>
      <Switch on={running} label="Cast on" small disabled={busy} onchange={onToggle} />
    </div>
    <div class="small path">
      {#if running && info}
        {info.input}<br />to {info.output}
      {:else if running}
        Cleaning your mic
      {:else}
        Turn on to clean your mic
      {/if}
    </div>
    <div class="meter" aria-hidden="true"><div bind:this={meter}></div></div>
  </div>
</aside>

<style>
  aside {
    --tint: rgba(18, 10, 30, 0.62);
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 18px;
    width: 212px;
    padding: 18px 14px;
    border-radius: 26px;
    overflow: hidden auto;
    scrollbar-width: none;
  }
  .logo {
    display: flex;
    align-items: center;
    gap: 11px;
    min-height: 44px;
    padding: 0 6px;
    border: 0;
    border-radius: 14px;
    background: transparent;
    font-size: 20px;
    font-weight: 700;
    letter-spacing: -0.01em;
  }
  .mark {
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 13px;
    background: #fff;
    color: #5a1fc7;
  }
  nav {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  nav button {
    display: flex;
    align-items: center;
    gap: 11px;
    min-height: 44px;
    padding: 0 13px;
    border: 0;
    border-radius: 14px;
    background: transparent;
    font-weight: 600;
    transition: background 0.3s, color 0.3s;
  }
  nav button:hover {
    background: rgba(255, 255, 255, 0.1);
  }
  nav button.on {
    background: #fff;
    color: var(--ink);
  }
  .live {
    display: grid;
    gap: 10px;
    margin-top: auto;
    padding: 8px 14px 14px;
    border-radius: 18px;
    background: rgba(255, 255, 255, 0.08);
  }
  .state {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 600;
  }
  .state :global(button) {
    margin-left: auto;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: #a99bbd;
  }
  .dot.good {
    background: var(--good);
  }
  .dot.bad {
    background: var(--bad);
  }
  .path {
    overflow-wrap: anywhere;
  }
  .meter {
    height: 6px;
    border-radius: 3px;
    background: rgba(255, 255, 255, 0.14);
    overflow: hidden;
  }
  .meter div {
    height: 100%;
    border-radius: 3px;
    background: #b182ff;
    transform: scaleX(0);
    transform-origin: left;
    transition: transform 0.06s linear;
  }
</style>
