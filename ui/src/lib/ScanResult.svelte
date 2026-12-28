<script>
  // After the scan: what the mic can do, which vibe the user wants, hearing themselves in it, saving it.
  // Nothing in Cast changes before they save.
  import { onMount, tick } from 'svelte';
  import * as api from './api.js';
  import { own } from './own.svelte.js';
  import { ICONS } from './presets.js';
  import { VIBES, caution, findings, stylesFor, suggest } from './vibes.js';

  let { report, input, output, bars, onRecord, onSave, onTune, onAgain, onHome } = $props();

  let step = $state('mic'); // mic | vibe | try | save | saved
  let vibe = $state('real');
  let pick = $state(0);
  let side = $state('cast'); // raw | cast
  let clip = $state('scan'); // scan | mine
  let left = $state(null); // seconds of recording left
  let player = $state({ loading: false, playing: false, position: 0, duration: 0, error: null });
  let problem = $state('');
  let name = $state('');
  let busy = $state(false);
  let root = $state();

  let found = $derived(findings(report));
  let styles = $derived(stylesFor(vibe, $state.snapshot(report)));
  let style = $derived(styles[pick]);
  let recording = $derived(left !== null);
  let at = $derived(player.playing && player.duration ? player.position / player.duration : -1);

  onMount(() => {
    const offs = [
      api.on('preview', (s) => (player = s)),
      api.on('record', (r) => {
        if (left === null) return;
        left = r.left ?? null;
        if (r.left != null) return;
        problem = r.error ?? '';
        if (r.error) return;
        clip = 'mine';
        side = 'cast';
        play(); // they hear themselves without another click
      }),
    ];
    return () => offs.forEach((off) => off());
  });

  async function go(next) {
    api.previewStop().catch(() => {});
    if (recording) api.recordStop().catch(() => {});
    left = null;
    problem = '';
    step = next;
    await tick();
    root?.querySelector('h1')?.focus();
    root?.closest('main')?.scrollTo(0, 0);
  }
  function choose(v, i = 0) {
    vibe = v;
    pick = i;
    go('try');
  }

  function play() {
    problem = '';
    const rest = styles.filter((s) => s !== style).map((s) => $state.snapshot(s.params));
    api.previewPlay(side === 'cast', $state.snapshot(style.params), rest, output).catch((e) => (problem = String(e)));
  }
  const stop = () => api.previewStop().catch(() => {});
  function pickStyle(i) {
    pick = i;
    side = 'cast';
    if (!recording) play(); // carries on at the same spot
  }
  function setSide(s) {
    side = s;
    if (player.playing || player.loading) play();
  }
  async function record() {
    if (recording) return api.recordStop();
    problem = '';
    left = 10;
    try {
      await onRecord();
      await api.recordStart(input);
    } catch (e) {
      left = null;
      problem = String(e);
    }
  }

  function toSave() {
    const taken = (n) => own.styles.some((s) => s.name.toLowerCase() === n.toLowerCase());
    let n = 2;
    name = style.name;
    while (taken(name)) name = `${style.name} ${n++}`;
    go('save');
  }
  async function save(e) {
    e.preventDefault();
    if (!name.trim()) return (problem = 'Give your style a name first.');
    busy = true;
    problem = '';
    try {
      await onSave({ name: name.trim(), icon: style.icon, params: $state.snapshot(style.params) });
      go('saved');
    } catch (err) {
      problem = String(err?.message ?? err);
    } finally {
      busy = false;
    }
  }
</script>

{#snippet glyph(d)}<svg aria-hidden="true" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path {d} /></svg>{/snippet}
{#snippet facts(title, list, none)}
  <section class="card">
    <h2>{title}</h2>
    <ul class="facts">
      {#each list as [grade, what, detail] (what)}
        <li>
          {#if grade}<b class:low={grade > 'B'} aria-label="Grade {grade}">{grade}</b>{:else}<b class="low" aria-hidden="true">!</b>{/if}
          <span>{what}<small>{detail}</small></span>
        </li>
      {:else}<li>{none}</li>{/each}
    </ul>
  </section>
{/snippet}

<div class="flow" bind:this={root}>
  {#if step === 'mic'}
    <h1 tabindex="-1">Your mic</h1>
    <section class="hero verdict">
      <span class="letter" role="img" aria-label="Overall grade {report.grades.overall}">{report.grades.overall}</span>
      <div>
        <h2>{found.verdict}</h2>
        {#if report.listened}<p>The AI listener compared {report.listened.versions} versions of your voice. It rates your plain mic {report.listened.before.toFixed(1)} of 5, and {report.listened.after.toFixed(1)} with the settings it chose.</p>{/if}
        <p>Cast knows how to fit itself to this mic now. Nothing has changed yet.</p>
      </div>
    </section>
    <div class="cols">
      {@render facts('What it does well', found.good, 'Nothing stood out this time.')}
      {@render facts('What holds it back', found.bad, 'Nothing big.')}
      <section class="card">
        <h2>Make it even better</h2>
        {#if report.tips.length}<ul>{#each report.tips as t (t)}<li>{t}</li>{/each}</ul>{:else}<p>Nothing to fix by hand.</p>{/if}
      </section>
    </div>
    <div class="foot">
      <button class="pill outline" onclick={onAgain}>Scan again</button>
      <button class="pill white" onclick={() => go('vibe')}>Choose your sound</button>
    </div>
  {:else if step === 'vibe'}
    <h1 tabindex="-1">How do you want to sound?</h1>
    <p>Nothing changes yet. You will hear a few styles in your own voice first.</p>
    <div class="vibes">
      {#each Object.entries(VIBES) as [id, v] (id)}
        {@const warn = caution(id, report)}
        <button class="vibe" onclick={() => choose(id)}>
          {@render glyph(ICONS[v.icon])}<b>{v.name}</b><span>{v.text}</span>{#if warn}<em>{warn}</em>{/if}
        </button>
      {/each}
      <button class="vibe" onclick={() => choose(...suggest(report))}>
        {@render glyph(ICONS.star)}<b>I'm not sure</b><span>Start with the one that suits your mic best.</span>
      </button>
    </div>
    <div class="foot"><button class="pill outline" onclick={() => go('mic')}>Back</button></div>
  {:else if step === 'try'}
    <div class="top"><h1 tabindex="-1">Hear yourself</h1><small>{VIBES[vibe].name}, fitted to your mic</small></div>
    <div class="try">
      <div class="picks" role="group" aria-label="Styles">
        {#each styles as s, i (s.name)}
          <button class="pick" aria-pressed={pick === i} onclick={() => pickStyle(i)}>{s.name}<small>{s.text}</small></button>
        {/each}
      </div>
      <section class="hero stage">
        <div><h2>{style.name}</h2><p>{style.text}</p></div>
        <div class="bars">
          {#if recording}
            <p role="status">Say anything, the way you normally talk</p>
          {:else}
            {#each bars as h, i (i)}<i class:on={i / bars.length <= at} style:height="{8 + 84 * h}%"></i>{/each}
          {/if}
        </div>
        <div class="row">
          <button class="pill rec" onclick={record}>{recording ? `Stop, ${Math.ceil(left)}` : clip === 'scan' ? 'Record yourself' : 'Record again'}</button>
          <button class="pill white play" disabled={recording || (player.loading && !player.playing)} onclick={player.playing ? stop : play}>
            {player.playing ? 'Stop' : player.loading ? 'Getting ready' : clip === 'scan' ? 'Play my scan' : 'Play my recording'}
          </button>
          <div class="seg" role="group" aria-label="What you hear">
            <button aria-pressed={side === 'raw'} class:on={side === 'raw'} onclick={() => setSide('raw')}>Before</button>
            <button aria-pressed={side === 'cast'} class:on={side === 'cast'} onclick={() => setSide('cast')}>This style</button>
          </div>
        </div>
        {#if problem || player.error}<p class="notice bad" role="alert">{problem || player.error}</p>{/if}
        <p class="small">All styles play equally loud. Use headphones. Recordings stay in memory and are deleted when you leave Scan.</p>
      </section>
    </div>
    <div class="foot">
      <button class="pill outline" onclick={() => go('vibe')}>Try another vibe</button>
      <button class="pill outline" onclick={() => onTune(style.name, $state.snapshot(style.params))}>Fine-tune on Chain</button>
      <button class="pill white" onclick={toSave}>I like this one</button>
    </div>
  {:else if step === 'save'}
    <h1 tabindex="-1">Save your style</h1>
    <form class="card" id="save-style" onsubmit={save}>
      <label>Name<input class="input" bind:value={name} oninput={() => (problem = '')} maxlength="20" autocomplete="off" spellcheck="false" /></label>
      <p class="small">It goes on your wheel on Home. My mic is updated too, with only the fixes from this scan. You can change your style any time on Chain.</p>
      {#if problem}<p class="notice bad" role="alert">{problem}</p>{/if}
    </form>
    <div class="foot">
      <button class="pill outline" onclick={() => go('try')}>Back</button>
      <button class="pill white" form="save-style" disabled={busy}>Save and turn on</button>
    </div>
  {:else}
    <h1 tabindex="-1">{name.trim()} is saved</h1>
    <section class="hero verdict"><div>
      <h2>That's your sound now</h2>
      <p>Find it on the wheel on Home. My mic is there for only the fixes from the scan.</p>
    </div></section>
    <div class="foot">
      <button class="pill outline" onclick={() => go('try')}>Save another one</button>
      <button class="pill white" onclick={onHome}>Go to Home</button>
    </div>
  {/if}
</div>

<style>
  .flow {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  h1:focus {
    outline: none;
  }
  .top {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 6px 20px;
  }
  .verdict {
    display: flex;
    align-items: center;
    gap: 28px;
    padding: 24px 30px;
  }
  .hero h2 {
    font-size: 30px;
    line-height: 1.15;
    letter-spacing: -0.02em;
    text-wrap: balance;
  }
  .hero p {
    margin-top: 6px;
    color: #ebe0ff;
  }
  .letter {
    font-size: 96px;
    font-weight: 700;
    line-height: 0.9;
  }
  .cols {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(270px, 1fr));
    gap: 14px;
  }
  .card h2 {
    margin-bottom: 12px;
  }
  ul {
    display: grid;
    gap: 10px;
    margin: 0;
    padding-left: 18px;
  }
  .facts {
    padding: 0;
    list-style: none;
  }
  .facts li {
    display: flex;
    gap: 14px;
    font-weight: 600;
  }
  .facts b {
    flex: none;
    width: 20px;
    font-size: 24px;
    line-height: 1.2;
    text-align: center;
  }
  .facts b.low {
    color: var(--warn);
  }
  .facts small {
    display: block;
    font-weight: 400;
  }
  .foot {
    margin-top: auto;
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 10px;
    padding-top: 6px;
  }
  .foot > :first-child {
    margin-right: auto;
  }
  .vibes {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
    gap: 14px;
  }
  .vibe,
  .pick {
    border: 1px solid rgba(255, 255, 255, 0.3);
    background: var(--card);
    text-align: left;
  }
  .vibe {
    display: grid;
    align-content: start;
    gap: 6px;
    min-height: 146px;
    padding: 18px 22px;
    border-radius: 24px;
  }
  .vibe:hover,
  .pick:hover {
    border-color: #fff;
  }
  .vibe b {
    font-size: 21px;
    font-weight: 600;
    line-height: 1.2;
  }
  .vibe em {
    font-size: 13px;
    font-style: normal;
    color: var(--warn);
  }
  .try {
    display: grid;
    grid-template-columns: 250px minmax(0, 1fr);
    gap: 14px;
  }
  .picks {
    display: grid;
    align-content: start;
    gap: 10px;
  }
  .pick {
    min-height: 72px;
    padding: 12px 18px;
    border-radius: 20px;
    font-size: 17px;
    font-weight: 600;
  }
  .pick small {
    display: block;
    font-weight: 400;
  }
  .pick[aria-pressed='true'] {
    background: #fff;
    color: #1a0b38;
  }
  .pick[aria-pressed='true'] small {
    color: #4a3a6b;
  }
  .stage {
    display: grid;
    align-content: start;
    gap: 14px;
    padding: 24px 28px;
  }
  .bars {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 3px;
    height: 84px;
    padding: 0 14px;
    border-radius: 18px;
    background: rgba(20, 4, 56, 0.5);
  }
  .bars i {
    flex: 1 1 4px;
    max-width: 5px;
    border-radius: 2px;
    background: rgba(255, 255, 255, 0.32);
  }
  .bars i.on {
    background: #fff;
  }
  .bars p {
    margin: auto;
    text-align: center;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
  }
  .rec {
    background: var(--bad);
    color: #1a0b38;
  }
  .play {
    min-width: 164px;
  }
  .seg {
    width: 200px;
  }
  form {
    display: grid;
    gap: 16px;
  }
  label {
    display: grid;
    gap: 6px;
    max-width: 360px;
    font-weight: 600;
  }
  @media (max-width: 1000px) {
    .try {
      grid-template-columns: minmax(0, 1fr);
    }
    .picks {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
    .pick {
      min-height: 48px;
      padding: 10px 14px;
    }
    .pick small {
      display: none;
    }
  }
</style>
