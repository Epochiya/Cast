<script>
  import * as api from './api.js';
  import { LOOKS, appLook, presetName, specId, styleIcon, summary } from './presets.js';
  import { own, isOwn } from './own.svelte.js';
  import AppStyle from './AppStyle.svelte';
  import Switch from './Switch.svelte';
  import Tile from './Tile.svelte';
  import Wave from './Wave.svelte';

  let {
    settings = $bindable(),
    params,
    bypass = $bindable(),
    running,
    muted,
    busy,
    stats,
    sparks,
    wave,
    pttKey,
    hasMyMic,
    styleId,
    changed,
    presetList,
    onStyles,
    onNew,
    onEditStyle,
    onSave,
    onUndo,
    profiles,
    autoActive,
    onToggle,
    onMute,
    onHear,
    onPick,
    onEdit,
    onScan,
    onProfiles,
    onError,
  } = $props();

  const LEVELS = [
    ['subtle', 'Light'],
    ['balanced', 'Balanced'],
    ['broadcast', 'Strong'],
  ];

  let noise = $derived(params?.denoise.max_reduction_db ?? 30);
  let raw = $derived(bypass === 'raw');
  let live = $derived(running && !muted && !bypass);

  // How much quieter the background is after Cast, as the engine measures it in the gaps between words.
  let cut = $derived.by(() => {
    if (!live || stats?.noise_in_db == null || stats?.noise_out_db == null) return null;
    return Math.round(100 * Math.max(0, Math.min(1, 1 - 10 ** ((stats.noise_out_db - stats.noise_in_db) / 20))));
  });
  let greeting = $derived(busy ? 'Starting up' : !running ? 'Cast is off' : muted ? 'Mic is off' : bypass ? 'Raw mic' : 'Cast is on');
  // What the big button in the middle says: state, detail, what a click does.
  let center = $derived(
    !running
      ? ['off', 'Off', busy ? 'Starting' : 'Mic is closed', busy ? '' : 'Click to turn on']
      : muted
        ? ['muted', 'Muted', 'Nobody hears you', 'Click to talk']
        : bypass
          ? ['raw', 'Raw', 'Nothing cut', 'Click to mute']
          : ['live', 'Live', cut == null ? 'Listening' : `${cut}% noise cut`, 'Click to mute'],
  );
  let mine = $derived(isOwn(styleId));
  let blurb = $derived(
    !running
      ? 'Turn Cast on, then pick CABLE Output as the microphone in Discord, OBS or your game.'
      : muted && pttKey
        ? `Hold ${pttKey} to talk.`
        : raw
          ? 'This is what they would hear without Cast.'
          : (LOOKS[styleId]?.blurb ?? summary(presetList.find((p) => p.id === styleId)?.params)),
  );
  let nodes = $derived.by(() => {
    const ids = own.wheel.filter((id) => id === 'my-mic' || presetList.some((p) => p.id === id));
    const list = [...ids.map((id) => ({ id, name: presetName(id), icon: styleIcon(id) })), { id: 'add', name: 'Add style', icon: 'M12 5v14M5 12h14' }];
    return list.map((n, i) => {
      const a = -Math.PI / 2 + (i * 2 * Math.PI) / list.length;
      return { ...n, x: 183 + 138 * Math.cos(a) - 42, y: 166 + 138 * Math.sin(a) - 25 };
    });
  });

  // The soft disc behind the button swells with what Cast sends out.
  let disc;
  $effect(() => {
    if (!running || muted || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    let raf = 0;
    let size = 0;
    const beat = () => {
      const now = wave.out[(wave.n - 1 + wave.out.length) % wave.out.length] || 0;
      size += (now - size) * 0.18;
      disc?.style.setProperty('transform', `scale(${(1 + size * 0.07).toFixed(3)})`);
      raf = requestAnimationFrame(beat);
    };
    raf = requestAnimationFrame(beat);
    return () => {
      cancelAnimationFrame(raf);
      disc?.style.removeProperty('transform');
    };
  });

  // ---- per app ----
  let auto = $derived(profiles?.auto ?? false);
  let rules = $derived(profiles?.apps ?? []);
  let active = $derived(running && auto && !profiles?.paused ? (autoActive ?? profiles?.active) : null);
  let choosing = $state(null); // the popup: { exe }, exe null = add an app
  const setAuto = (on) => api.setAuto(on).then(onProfiles).catch(onError);
</script>

<div class="page">
  <header class="bar">
    <h1 class="in" style="--d: 0.3s">{greeting}</h1>
    <div class="row in" style="--d: 0.4s">
      <button class="pill lift {settings.monitor.enabled ? 'white' : 'soft'}" aria-pressed={settings.monitor.enabled} onclick={onHear}>
        {settings.monitor.enabled ? 'Hearing yourself' : 'Hear yourself'}
      </button>
      <button class="pill lift" onclick={onScan}>Scan my mic</button>
    </div>
  </header>

  <div class="top">
    <section class="hero in" class:dim={!running || muted} aria-label="Style" style="--d: 0.4s">
      <div class="copy">
        <span class="chip">{changed ? 'Changed, not saved' : mine ? 'Your style' : styleId === 'my-mic' ? 'From your scan' : 'Ready-made style'}</span>
        <h2>{presetName(styleId)}</h2>
        <p>{blurb}</p>
        <div class="row">
          {#if changed}
            <button class="pill white lift" onclick={onSave}>{mine ? `Save changes to "${presetName(styleId)}"` : 'Save as a new style'}</button>
            {#if mine}<button class="pill outline lift" onclick={onNew}>Save as new</button>{/if}
            <button class="pill outline lift" onclick={onUndo}>Undo</button>
          {:else}
            <button class="pill outline lift" onclick={mine ? onEditStyle : onNew}>{mine ? 'Edit style' : 'Make it mine'}</button>
          {/if}
          {#if running && !muted}
            <button class="pill outline lift" aria-pressed={!!bypass} onclick={() => (bypass = bypass ? null : 'raw')}>{bypass ? 'Back to clean' : 'Compare raw'}</button>
          {/if}
        </div>
      </div>
      <div class="wheel">
        <svg width="366" height="352" viewBox="0 0 366 352" fill="none" aria-hidden="true">
          <circle cx="183" cy="166" r="138" stroke="rgba(255,255,255,.2)" stroke-dasharray="2 7" stroke-linecap="round" />
          <circle bind:this={disc} class="voice" cx="183" cy="166" r="86" fill="rgba(255,255,255,.2)" />
          <circle id="live-ring" cx="183" cy="166" r="81" stroke="rgba(255,255,255,.25)" stroke-width="10" />
          <circle class="ring" cx="183" cy="166" r="81" stroke="#fff" stroke-width="10" stroke-linecap="round" pathLength="100" stroke-dasharray="100 100" stroke-dashoffset={100 - (cut ?? 0)} style:opacity={cut ? 1 : 0} transform="rotate(-90 183 166)" />
        </svg>
        <button class="center {center[0]}" disabled={busy} onclick={running ? onMute : onToggle}>
          <b>{center[1]}</b><span class="num">{center[2]}</span><small>{center[3]}</small>
        </button>
        {#each nodes as n, i (n.id)}
          {@const on = styleId === n.id}
          <button
            class="node in"
            class:on
            class:add={n.id === 'add'}
            class:empty={n.id === 'my-mic' && !hasMyMic}
            title={n.name}
            aria-pressed={n.id === 'add' ? undefined : on}
            aria-haspopup={n.id === 'add' ? 'dialog' : undefined}
            aria-label={n.id === 'my-mic' && !hasMyMic ? 'My mic: scan your mic to make this style' : n.name}
            style:left="{n.x.toFixed(1)}px"
            style:top="{n.y.toFixed(1)}px"
            style:--d="{0.6 + i * 0.05}s"
            onclick={() => (n.id === 'add' ? onStyles() : onPick(n.id))}
          >
            <i><svg aria-hidden="true" width="23" height="23" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d={n.icon} /></svg></i>
            <span>{n.name}</span>
          </button>
        {/each}
      </div>
    </section>

    <section class="card apps in" style="--d: 0.5s">
      <div class="apphead">
        <h2>Your apps</h2>
        {#if rules.length}<Switch on={auto} label="Switch styles automatically" onchange={setAuto} />{/if}
      </div>
      <p class="small">
        {rules.length
          ? 'While one of these listens to Cast, it gets its own style. Then Cast goes back to yours.'
          : 'Want a different sound in one app? Add it, and Cast switches by itself.'}
      </p>
      {#if rules.length}
        <div class="applist" class:idle={!auto}>
          {#each rules as r (r.exe)}
            {@const app = appLook(r.exe)}
            {@const style = specId(r.preset) === 'off' ? 'Raw mic' : presetName(specId(r.preset))}
            <button class="app" class:on={active?.source === 'app' && active.reason.toLowerCase().includes(r.exe.toLowerCase())} aria-label="{app.name} uses {style}. Change" aria-haspopup="dialog" onclick={() => (choosing = { exe: r.exe })}>
              <span class="tile" style:background={app.color}>{app.letter}</span>
              <span class="name">{app.name}<small>{style}</small></span>
            </button>
          {/each}
        </div>
      {/if}
      <button class="pill outline add-app" disabled={!profiles} onclick={() => (choosing = { exe: null })}>Add an app</button>
      {#if running && auto && profiles?.paused}
        <small>Paused, because you picked a style yourself. It resumes when an app joins or leaves.</small>
      {/if}
    </section>
  </div>

  <div class="tiles">
    <Tile label="Mic in" value={running && stats ? stats.in_db : null} unit="dB" points={sparks.in} delay="0.55s" />
    <Tile label="Voice out" value={running && stats && !muted && stats.lufs > -60 ? stats.lufs : null} unit="LUFS" points={sparks.out} hot={live} delay="0.6s" />
    <Tile label="Room noise" value={running && !muted ? (stats?.noise_out_db ?? null) : null} unit="dB" points={sparks.noise} delay="0.65s" />
    <Tile label="Delay" value={running && stats ? stats.latency_ms : null} unit="ms" points={sparks.delay} delay="0.7s" />
  </div>

  <section class="card well strip in" style="--d: 0.75s">
    <div class="wave"><Wave {wave} {running} bypass={!!bypass} {muted} /></div>
    <div class="strength">
      <label class="noise">
        <span>Noise removal <b class="num">{noise <= 0 ? 'Off' : noise >= 60 ? 'Maximum' : `${Math.round(noise)} dB`}</b></span>
        <input type="range" min="0" max="60" step="1" value={noise} oninput={(e) => onEdit({ 'denoise.max_reduction_db': Number(e.currentTarget.value) })} />
      </label>
      <span id="strength">Overall strength</span>
      <div class="seg" role="radiogroup" aria-labelledby="strength">
        {#each LEVELS as [id, label] (id)}
          <button role="radio" aria-checked={settings.intensity === id} class:on={settings.intensity === id} onclick={() => (settings.intensity = id)}>{label}</button>
        {/each}
      </div>
    </div>
  </section>
</div>

{#if choosing}
  <AppStyle exe={choosing.exe} {profiles} {hasMyMic} {onProfiles} onClose={() => (choosing = null)} />
{/if}

<style>
  .top {
    display: flex;
    flex-wrap: wrap;
    gap: 14px;
  }
  .hero {
    position: relative;
    flex: 999 1 560px;
    min-width: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 18px;
    padding: 20px 20px 20px 28px;
    overflow: hidden;
  }
  /* The off/muted look fades over the violet: gradients themselves can't transition. */
  .hero::before {
    content: '';
    position: absolute;
    inset: 0;
    background: linear-gradient(120deg, #2a1c40, #150c24);
    opacity: 0;
    transition: opacity 0.5s;
  }
  .hero.dim::before {
    opacity: 1;
  }
  .hero > * {
    position: relative;
    z-index: 1; /* above ::before, also when the wheel is moved first */
  }
  .copy {
    flex: 1 1 215px;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 14px;
  }
  .copy h2 {
    font-size: 38px;
    line-height: 1.12;
    letter-spacing: -0.03em;
    text-wrap: balance;
    overflow-wrap: anywhere;
  }
  .copy p {
    max-width: 34ch;
    color: #ebe0ff;
  }
  .copy .row {
    margin-top: 6px;
  }
  .chip {
    padding: 5px 13px;
    border-radius: 14px;
    background: rgba(255, 255, 255, 0.17);
    font-size: 13px;
    font-weight: 600;
  }
  .wheel {
    position: relative;
    flex: none;
    width: 366px;
    height: 352px;
    margin: 0 auto;
  }
  .wheel > svg {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }
  /* Too narrow for both side by side: the big button first. */
  @media (max-width: 980px) {
    .wheel {
      order: -1;
    }
  }
  .voice {
    transform-origin: 183px 166px;
  }
  .ring {
    transition: stroke-dashoffset 1s cubic-bezier(0.3, 0.8, 0.2, 1), opacity 0.3s;
  }
  .center {
    position: absolute;
    left: 108px;
    top: 91px;
    width: 150px;
    height: 150px;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: rgba(20, 4, 56, 0.62);
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 4px;
    transition: background 0.25s, color 0.25s;
  }
  .center:hover {
    background: rgba(20, 4, 56, 0.82);
  }
  .center:disabled {
    opacity: 1;
  }
  .center b {
    font-size: 40px;
    line-height: 1;
    font-weight: 800;
    letter-spacing: -0.04em;
  }
  .center span {
    font-weight: 600;
  }
  .center small {
    color: inherit;
  }
  .center.muted {
    background: var(--bad);
    color: var(--ink);
  }
  .center.off {
    background: #fff;
    color: var(--ink);
  }
  .node {
    position: absolute;
    width: 84px;
    padding: 0;
    border: 0;
    border-radius: 14px;
    background: transparent;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 3px;
    font-size: 13px;
    line-height: 1.15;
    font-weight: 600;
  }
  .node i {
    display: grid;
    place-items: center;
    width: 50px;
    height: 50px;
    border-radius: 50%;
    border: 1px solid rgba(255, 255, 255, 0.4);
    background: rgba(20, 4, 56, 0.55);
    transition: transform 0.35s var(--ease), background 0.25s, color 0.25s;
  }
  .node span {
    max-width: 84px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .node:hover i {
    transform: scale(1.1);
  }
  .node.on {
    font-weight: 800;
  }
  .node.on i {
    background: #fff;
    color: #5a1fc7;
  }
  .node.empty i {
    border-style: dashed;
  }
  .node.add i {
    border: 2px dashed #fff;
    background: transparent;
  }
  .apps {
    flex: 1 1 270px;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 20px;
  }
  .apphead {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .applist {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(210px, 1fr));
    gap: 10px;
    transition: opacity 0.25s;
  }
  .applist.idle {
    opacity: 0.6;
  }
  .app {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 56px;
    padding: 6px 12px;
    border: 1px solid transparent;
    border-radius: 16px;
    text-align: left;
    background: rgba(12, 6, 22, 0.38);
    transition: background 0.25s, color 0.25s;
  }
  .app.on {
    background: #fff;
    color: var(--ink);
  }
  .app:hover {
    border-color: rgba(255, 255, 255, 0.5);
  }
  .app.on small {
    color: #4a3a6b;
  }
  .app small {
    display: block;
    font-weight: 400;
  }
  .add-app {
    align-self: flex-start;
  }
  .tile {
    flex: none;
    display: grid;
    place-items: center;
    width: 34px;
    height: 34px;
    border-radius: 11px;
    color: #fff;
    font-weight: 700;
  }
  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 600;
  }
  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
    gap: 14px;
  }
  .strip {
    flex: 1;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 14px 28px;
    padding: 12px 20px;
    border-radius: 24px;
  }
  .wave {
    flex: 999 1 280px;
    position: relative;
    min-width: 0;
    align-self: stretch;
    min-height: 78px;
  }
  .noise span {
    display: flex;
    justify-content: space-between;
  }
  .noise input {
    width: 100%;
  }
  .strength {
    flex: 1 1 250px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-weight: 600;
  }
</style>
