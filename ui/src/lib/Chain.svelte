<script>
  // Every stage of the chain in signal order: an on/off switch, one line on what it does, its
  // main knob, and "Advanced" for the rest. Editing anything switches to the "Custom" preset and
  // applies live.
  let { params, onEdit } = $props();

  const STAGES = [
    {
      title: 'Input gain',
      desc: 'Brings your mic up or down so speech peaks land around -12 dBFS. Mic Scan sets it.',
      main: [{ path: 'input_gain_db', label: 'Gain', min: -12, max: 24, step: 0.5, unit: 'dB' }],
    },
    {
      title: 'Noise removal',
      desc: 'The AI. How far it may turn background noise down (60 or more = no limit).',
      main: [{ path: 'denoise.max_reduction_db', label: 'Max reduction', min: 0, max: 100, step: 1, unit: 'dB' }],
    },
    {
      title: 'Other voices',
      desc: 'Turns down people talking near you. Adds 13 ms.',
      toggle: 'voices.enabled',
    },
    {
      title: 'Rumble filter',
      desc: 'Cuts low thumps and traffic rumble. Off unless Mic Scan finds rumble.',
      toggle: 'highpass.enabled',
      main: [{ path: 'highpass.hz', label: 'Cutoff', min: 40, max: 200, step: 5, unit: 'Hz' }],
    },
    {
      title: 'Hum removal',
      desc: 'Notches out mains hum and its harmonics. On when Mic Scan hears hum.',
      toggle: 'hum.enabled',
      main: [{ path: 'hum.mains_hz', label: 'Mains', options: [50, 60], unit: 'Hz' }],
      advanced: [{ path: 'hum.harmonics', label: 'Harmonics', min: 1, max: 8, step: 1, unit: '' }],
    },
    {
      title: 'Expander',
      desc: 'Gently turns the gaps between words down. Never chops.',
      toggle: 'expander.enabled',
      main: [{ path: 'expander.threshold_db', label: 'Threshold', min: -70, max: -30, step: 1, unit: 'dB' }],
      advanced: [
        { path: 'expander.range_db', label: 'Range', min: 0, max: 30, step: 1, unit: 'dB' },
        { path: 'expander.ratio', label: 'Ratio', min: 1, max: 4, step: 0.1, unit: ':1' },
        { path: 'expander.release_ms', label: 'Release', min: 20, max: 1000, step: 10, unit: 'ms' },
      ],
    },
    {
      title: 'Pop filter',
      desc: 'Catches "p" and "b" pops: only sudden low-end jumps.',
      toggle: 'plosive.enabled',
      main: [{ path: 'plosive.max_reduction_db', label: 'Max cut', min: 0, max: 18, step: 1, unit: 'dB' }],
      advanced: [
        { path: 'plosive.threshold_db', label: 'Threshold', min: -40, max: -6, step: 1, unit: 'dB' },
        { path: 'plosive.cutoff_hz', label: 'Low band', min: 60, max: 300, step: 10, unit: 'Hz' },
      ],
    },
    {
      title: 'EQ',
      desc: 'Corrects your tone. Each band at most 6 dB.',
      toggle: 'eq.enabled',
      main: [
        { path: 'eq.boom_db', label: 'Boom 150 Hz', min: -6, max: 6, step: 0.5, unit: 'dB' },
        { path: 'eq.mud_db', label: 'Mud 300 Hz', min: -6, max: 6, step: 0.5, unit: 'dB' },
        { path: 'eq.box_db', label: 'Box 800 Hz', min: -6, max: 6, step: 0.5, unit: 'dB' },
        { path: 'eq.harsh_db', label: 'Harsh 3.5 kHz', min: -6, max: 6, step: 0.5, unit: 'dB' },
        { path: 'eq.air_db', label: 'Air 10 kHz', min: -6, max: 6, step: 0.5, unit: 'dB' },
      ],
    },
    {
      title: 'De-esser',
      desc: 'Softens sharp "s" sounds.',
      toggle: 'deesser.enabled',
      main: [{ path: 'deesser.max_reduction_db', label: 'Max cut', min: 0, max: 12, step: 0.5, unit: 'dB' }],
      advanced: [
        { path: 'deesser.threshold_db', label: 'Threshold', min: -45, max: -12, step: 1, unit: 'dB' },
        { path: 'deesser.freq_hz', label: 'Frequency', min: 3000, max: 10000, step: 100, unit: 'Hz' },
      ],
    },
    {
      title: 'Compressor',
      desc: 'Evens out loud and quiet moments.',
      toggle: 'compressor.enabled',
      main: [{ path: 'compressor.ratio', label: 'Ratio', min: 1, max: 10, step: 0.1, unit: ':1' }],
      advanced: [
        { path: 'compressor.threshold_db', label: 'Threshold', min: -40, max: -6, step: 1, unit: 'dB' },
        { path: 'compressor.knee_db', label: 'Knee', min: 0, max: 12, step: 1, unit: 'dB' },
        { path: 'compressor.attack_ms', label: 'Attack', min: 0.5, max: 100, step: 0.5, unit: 'ms' },
        { path: 'compressor.release_ms', label: 'Release', min: 20, max: 1000, step: 10, unit: 'ms' },
        { path: 'compressor.makeup_db', label: 'Makeup', min: -12, max: 12, step: 0.5, unit: 'dB' },
      ],
    },
    {
      title: 'Tone',
      desc: 'Warmth adds body at 180 Hz; presence adds clarity at 4 kHz.',
      main: [
        { path: 'tone.warmth_db', label: 'Warmth', min: -6, max: 6, step: 0.5, unit: 'dB' },
        { path: 'tone.presence_db', label: 'Presence', min: -6, max: 6, step: 0.5, unit: 'dB' },
      ],
    },
    {
      title: 'Breath control',
      desc: 'Turns breaths down by a set amount. Never deletes them.',
      toggle: 'breath.enabled',
      main: [{ path: 'breath.reduction_db', label: 'Reduce by', min: 0, max: 20, step: 1, unit: 'dB' }],
    },
    {
      title: 'Auto gain',
      desc: 'Rides your level only while you talk, toward a target loudness.',
      toggle: 'agc.enabled',
      main: [{ path: 'agc.target_lufs', label: 'Target', min: -30, max: -10, step: 1, unit: 'LUFS' }],
      advanced: [
        { path: 'agc.max_gain_db', label: 'Max boost', min: 0, max: 18, step: 1, unit: 'dB' },
        { path: 'agc.max_cut_db', label: 'Max cut', min: 0, max: 18, step: 1, unit: 'dB' },
      ],
    },
    {
      title: 'Limiter',
      desc: 'Stops anything from going over the ceiling. Keep it on.',
      toggle: 'limiter.enabled',
      main: [{ path: 'limiter.ceiling_dbtp', label: 'Ceiling', min: -12, max: 0, step: 0.5, unit: 'dBTP' }],
      advanced: [{ path: 'limiter.release_ms', label: 'Release', min: 10, max: 500, step: 5, unit: 'ms' }],
    },
  ];

  let open = $state({});

  function get(path) {
    return path.split('.').reduce((o, k) => (o == null ? undefined : o[k]), params);
  }

  function fmt(v, k) {
    if (typeof v !== 'number') return '–';
    const digits = k.step < 1 ? 1 : 0;
    return `${v > 0 && k.unit === 'dB' && k.min < 0 ? '+' : ''}${v.toFixed(digits)}`;
  }
</script>

<section class="chain">
  <p class="intro">
    Your sound, stage by stage, in the order the audio flows. Changes apply live and are kept as the
    <strong>Custom</strong> preset.
  </p>
  {#if params}
    <ol>
      {#each STAGES as s, i (s.title)}
        {@const on = s.toggle ? get(s.toggle) : true}
        <li class="stage card" class:off={!on}>
          <div class="head">
            <span class="idx num">{i + 1}</span>
            <div class="what">
              <div class="title">{s.title}</div>
              <div class="desc">{s.desc}</div>
            </div>
            {#if s.toggle}
              <label class="switch">
                <input type="checkbox" checked={on} onchange={(e) => onEdit(s.toggle, e.currentTarget.checked)} />
                <span class="track" aria-hidden="true"></span>
                <span class="sr">{s.title} on</span>
              </label>
            {/if}
          </div>
          {#if s.main && on}
            <div class="knobs">
              {#each [...s.main, ...(open[s.title] ? (s.advanced ?? []) : [])] as k (k.path)}
                <label class="knob">
                  <span class="klabel">{k.label}</span>
                  {#if k.options}
                    <select value={get(k.path)} onchange={(e) => onEdit(k.path, Number(e.currentTarget.value))}>
                      {#each k.options as o}
                        <option value={o}>{o} {k.unit}</option>
                      {/each}
                    </select>
                  {:else}
                    <input
                      type="range"
                      min={k.min}
                      max={k.max}
                      step={k.step}
                      value={get(k.path)}
                      oninput={(e) => onEdit(k.path, Number(e.currentTarget.value))}
                    />
                    <span class="val num">{fmt(get(k.path), k)} {k.unit}</span>
                  {/if}
                </label>
              {/each}
            </div>
            {#if s.advanced}
              <button class="btn ghost more" onclick={() => (open[s.title] = !open[s.title])}>
                {open[s.title] ? 'Fewer controls' : 'Advanced'}
              </button>
            {/if}
          {/if}
        </li>
      {/each}
    </ol>
  {/if}
</section>

<style>
  .chain {
    flex: 1;
    overflow: auto;
    padding: 16px 20px 24px;
  }
  .intro {
    margin: 0 0 14px;
    color: var(--text-2);
  }
  ol {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(360px, 1fr));
    gap: 12px;
  }
  .stage {
    padding: 14px 16px;
    display: grid;
    gap: 12px;
    align-content: start;
    transition: opacity var(--t) var(--ease);
  }
  .stage.off {
    opacity: 0.6;
  }
  .head {
    display: flex;
    align-items: flex-start;
    gap: 12px;
  }
  .idx {
    flex: none;
    width: 24px;
    height: 24px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    font-size: 12px;
    color: var(--muted);
    border: 1px solid var(--border-strong);
  }
  .what {
    flex: 1;
    min-width: 0;
  }
  .title {
    font-weight: 700;
  }
  .desc {
    color: var(--muted);
    font-size: 12.5px;
  }
  .knobs {
    display: grid;
    gap: 8px;
  }
  .knob {
    display: grid;
    grid-template-columns: 110px 1fr 84px;
    align-items: center;
    gap: 10px;
    color: var(--text-2);
  }
  .knob select {
    grid-column: 2 / 4;
  }
  .klabel {
    font-size: 12.5px;
  }
  .val {
    text-align: right;
    font-size: 12.5px;
    color: var(--text);
  }
  input[type='range'] {
    width: 100%;
    accent-color: var(--accent);
  }
  .more {
    justify-self: start;
    height: 28px;
    padding: 0 6px;
    font-size: 12.5px;
  }
  .switch {
    position: relative;
    flex: none;
    width: 40px;
    height: 22px;
    cursor: pointer;
  }
  .switch input {
    position: absolute;
    inset: 0;
    opacity: 0;
    margin: 0;
    cursor: pointer;
  }
  .track {
    position: absolute;
    inset: 0;
    border-radius: 999px;
    background: var(--surface-3);
    border: 1px solid var(--border-strong);
    transition: background var(--t) var(--ease);
  }
  .track::after {
    content: '';
    position: absolute;
    top: 2px;
    left: 2px;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: var(--text-2);
    transition: transform var(--t) var(--ease), background var(--t) var(--ease);
  }
  .switch input:checked + .track {
    background: var(--accent);
    border-color: var(--accent);
  }
  .switch input:checked + .track::after {
    transform: translateX(18px);
    background: var(--accent-ink);
  }
  .switch input:focus-visible + .track {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
  }
</style>
