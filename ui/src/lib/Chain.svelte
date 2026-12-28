<script>
  import { STAGES, BANDS } from './stages.js';
  import StyleBar from './StyleBar.svelte';
  import Switch from './Switch.svelte';

  let { params, styleId, changed, fresh, bypass, onEdit, onSave, onUndo, onNew } = $props();
  let sel = $state(1);

  const get = (path) => path.split('.').reduce((o, k) => o?.[k], params);
  const isOn = (s) => (s.toggle ? get(s.toggle) : s.zero ? get(s.zero.path) > 0 : true);
  function toggle(s, i) {
    sel = i;
    if (s.toggle) onEdit({ [s.toggle]: !get(s.toggle) });
    else onEdit({ [s.zero.path]: get(s.zero.path) > 0 ? 0 : s.zero.on });
  }

  const signed = (v, digits) => `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(digits)}`;
  function show(k) {
    const v = get(k.path) ?? k.min;
    if (k.top && v >= k.max) return k.top;
    const digits = k.step < 1 ? 1 : 0;
    return `${k.min < 0 ? signed(v, digits) : v.toFixed(digits)}${k.unit === ':1' ? '' : ' '}${k.unit}`;
  }

  const band = (b) => (b.eq && !get('eq.enabled') ? 0 : Math.max(-6, Math.min(6, get(b.path))));
  function setBand(b, v) {
    const changes = { [b.path]: v };
    if (b.eq && !get('eq.enabled')) {
      // The EQ is off in this preset, so its stored bands are silent. Switch it on without letting
      // the other bands jump in.
      for (const o of BANDS) if (o.eq && o !== b) changes[o.path] = 0;
      changes['eq.enabled'] = true;
    }
    onEdit(changes);
  }
  let stage = $derived(STAGES[sel]);
</script>

<div class="page">
  <header class="bar">
    <h1 class="in">Chain</h1>
    {#if bypass}<span class="small in">Bypassed right now: you hear the raw mic</span>{/if}
  </header>

  <StyleBar {styleId} {changed} {fresh} {onSave} {onUndo} {onNew} />

  {#if params}
    <div class="cols">
      <section class="card list in" style="--d: 0.06s">
        <h2>In signal order</h2>
        {#each STAGES as s, i (s.name)}
          {@const on = isOn(s)}
          <div class="stage" class:sel={sel === i} class:off={!on}>
            <button class="pick" aria-pressed={sel === i} onclick={() => (sel = i)}>{s.name}</button>
            {#if s.toggle || s.zero}
              <Switch {on} label={s.name} small onchange={() => toggle(s, i)} />
            {/if}
          </div>
        {/each}
      </section>

      <div class="right">
        <section class="hero in" style="--d: 0.12s">
          <h2>{stage.name}</h2>
          <p>{stage.desc}</p>
          {#each stage.knobs as k (k.path)}
            <label class="knob">
              <span>{k.label}</span>
              {#if k.options}
                <select class="input" value={get(k.path)} onchange={(e) => onEdit({ [k.path]: Number(e.currentTarget.value) })}>
                  {#each k.options as o (o)}<option value={o}>{o} {k.unit}</option>{/each}
                </select>
              {:else}
                <input type="range" min={k.min} max={k.max} step={k.step} value={get(k.path)} disabled={!isOn(stage) && !stage.zero} oninput={(e) => onEdit({ [k.path]: Number(e.currentTarget.value) })} />
                <span class="num val">{show(k)}</span>
              {/if}
            </label>
          {/each}
        </section>

        <section class="card tone in" style="--d: 0.18s">
          <div>
            <h2>Tone</h2>
            <p class="small">Drag a column up to boost it, down to cut it. Double-click sets it back to zero.</p>
          </div>
          <div class="bands">
            {#each BANDS as b, i (b.path)}
              {@const v = band(b)}
              <label class="band">
                <span class="num">{signed(v, 1)}</span>
                <span class="tube in" style:--d="{0.2 + i * 0.04}s">
                  <span class="fill" style:height="{14 + ((v + 6) / 12) * 158}px"></span>
                  <span class="base"></span>
                  <input type="range" min="-6" max="6" step="0.5" value={v} aria-label="{b.name}, {b.at}" oninput={(e) => setBand(b, Number(e.currentTarget.value))} ondblclick={() => setBand(b, 0)} />
                </span>
                <span class="bname">{b.name}<small>{b.at}</small></span>
              </label>
            {/each}
          </div>
        </section>
      </div>
    </div>
  {/if}
</div>

<style>
  .cols {
    display: flex;
    flex-wrap: wrap;
    gap: 14px;
  }
  .list {
    flex: 1 1 270px;
    padding: 18px 14px;
  }
  .list h2 {
    margin: 0 8px 10px;
  }
  .stage {
    display: flex;
    align-items: center;
    min-height: 42px;
    padding-right: 10px;
    border-radius: 15px;
    transition: background 0.25s, color 0.25s;
  }
  .stage.sel {
    --track-off: #a99bbd;
    background: #fff;
    color: var(--ink);
  }
  .pick {
    flex: 1;
    min-width: 0;
    min-height: 42px;
    padding: 0 12px;
    border: 0;
    border-radius: 15px;
    background: transparent;
    text-align: left;
    font-weight: 600;
  }
  .off .pick {
    opacity: 0.72;
  }
  .right {
    flex: 999 1 420px;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .hero {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 10px;
    padding: 24px 28px;
  }
  .hero h2 {
    font-size: 28px;
    line-height: 1.15;
    letter-spacing: -0.02em;
  }
  .hero p {
    max-width: 56ch;
    color: #ebe0ff;
  }
  .knob {
    display: flex;
    align-items: center;
    gap: 16px;
    width: 100%;
    min-height: 44px;
    font-weight: 600;
  }
  .knob > span:first-child {
    min-width: 92px;
  }
  .knob input {
    flex: 1;
  }
  .knob select {
    width: auto;
  }
  .val {
    min-width: 76px;
    text-align: right;
    font-weight: 700;
  }
  .tone {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 18px;
  }
  .bands {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    gap: 8px;
  }
  .band {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    font-weight: 600;
  }
  .tube {
    position: relative;
    display: flex;
    flex-direction: column;
    justify-content: flex-end;
    gap: 4px;
    width: min(46px, 100%);
    height: 230px;
    border-radius: 11px;
  }
  .tube:focus-within {
    outline: 2px solid #fff;
    outline-offset: 3px;
  }
  .fill,
  .base {
    flex: none;
    border-radius: 11px;
  }
  .fill {
    background: repeating-linear-gradient(135deg, #a566ff 0 5px, #8240ec 5px 10px);
    transition: height 0.15s var(--ease);
  }
  .base {
    height: 52px;
    background: #0d0718;
  }
  .tube input {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    margin: 0;
    appearance: auto;
    opacity: 0;
    cursor: ns-resize;
    touch-action: none;
    writing-mode: vertical-lr;
    direction: rtl;
  }
  .bname {
    display: grid;
    text-align: center;
    font-size: 13px;
  }
  .bname small {
    font-weight: 400;
  }
</style>
