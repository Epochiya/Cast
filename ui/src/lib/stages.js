// The chain in signal order, in plain words. `path`s are fields of ChainParams (dsp/params.rs); the
// main knob comes first.
export const STAGES = [
  {
    name: 'Mic level',
    desc: 'Brings a quiet mic up, or a hot one down, before anything else happens. Mic Scan sets it for you.',
    knobs: [{ path: 'input_gain_db', label: 'Gain', min: -24, max: 24, step: 0.5, unit: 'dB' }],
  },
  {
    name: 'Noise removal',
    desc: 'The AI step. It separates speech from everything else and turns the rest down.',
    zero: { path: 'denoise.max_reduction_db', on: 30 },
    knobs: [{ path: 'denoise.max_reduction_db', label: 'At most', min: 0, max: 60, step: 1, unit: 'dB', top: 'No limit' }],
  },
  {
    name: 'Other voices',
    desc: 'Keeps only your voice and drops people talking near you. Adds 13 ms of delay.',
    toggle: 'voices.enabled',
    knobs: [],
  },
  {
    name: 'Rumble filter',
    desc: 'Cuts everything below your voice: desk bumps, traffic, the AC unit. Mic Scan turns it on when it hears rumble.',
    toggle: 'highpass.enabled',
    knobs: [{ path: 'highpass.hz', label: 'Below', min: 20, max: 200, step: 5, unit: 'Hz' }],
  },
  {
    name: 'Hum',
    desc: 'Notches out the buzz of mains power. 50 Hz in most of the world, 60 Hz in the Americas.',
    toggle: 'hum.enabled',
    knobs: [
      { path: 'hum.mains_hz', label: 'Mains', options: [50, 60], unit: 'Hz' },
      { path: 'hum.harmonics', label: 'Overtones', min: 1, max: 8, step: 1, unit: '' },
    ],
  },
  {
    name: 'Gate',
    desc: 'Turns the mic down gently in the gaps between sentences. It never chops a word.',
    toggle: 'expander.enabled',
    knobs: [
      { path: 'expander.range_db', label: 'Turn down by', min: 0, max: 30, step: 1, unit: 'dB' },
      { path: 'expander.threshold_db', label: 'Below', min: -70, max: -30, step: 1, unit: 'dB' },
      { path: 'expander.ratio', label: 'Ratio', min: 1, max: 4, step: 0.1, unit: ':1' },
      { path: 'expander.release_ms', label: 'Release', min: 20, max: 1000, step: 10, unit: 'ms' },
    ],
  },
  {
    name: 'Pops',
    desc: 'Catches the thump of hard P and B sounds.',
    toggle: 'plosive.enabled',
    knobs: [
      { path: 'plosive.max_reduction_db', label: 'At most', min: 0, max: 18, step: 1, unit: 'dB' },
      { path: 'plosive.threshold_db', label: 'Above', min: -40, max: -6, step: 1, unit: 'dB' },
      { path: 'plosive.cutoff_hz', label: 'Low band', min: 60, max: 300, step: 10, unit: 'Hz' },
    ],
  },
  {
    name: 'Sharp S',
    desc: 'Softens hissy S sounds without dulling the rest.',
    toggle: 'deesser.enabled',
    knobs: [
      { path: 'deesser.max_reduction_db', label: 'At most', min: 0, max: 12, step: 0.5, unit: 'dB' },
      { path: 'deesser.threshold_db', label: 'Above', min: -45, max: -12, step: 1, unit: 'dB' },
      { path: 'deesser.freq_hz', label: 'From', min: 3000, max: 10000, step: 100, unit: 'Hz' },
    ],
  },
  {
    name: 'Leveller',
    desc: 'Evens out quiet and loud words so nobody reaches for the volume.',
    toggle: 'compressor.enabled',
    knobs: [
      { path: 'compressor.ratio', label: 'Ratio', min: 1, max: 10, step: 0.1, unit: ':1' },
      { path: 'compressor.threshold_db', label: 'Above', min: -40, max: -6, step: 1, unit: 'dB' },
      { path: 'compressor.knee_db', label: 'Knee', min: 0, max: 12, step: 1, unit: 'dB' },
      { path: 'compressor.attack_ms', label: 'Attack', min: 0.5, max: 100, step: 0.5, unit: 'ms' },
      { path: 'compressor.release_ms', label: 'Release', min: 20, max: 1000, step: 10, unit: 'ms' },
      { path: 'compressor.makeup_db', label: 'Makeup', min: -12, max: 12, step: 0.5, unit: 'dB' },
    ],
  },
  {
    name: 'Breaths',
    desc: 'Turns breaths down between phrases. It never removes them completely.',
    toggle: 'breath.enabled',
    knobs: [{ path: 'breath.reduction_db', label: 'Turn down by', min: 0, max: 20, step: 1, unit: 'dB' }],
  },
  {
    name: 'Auto volume',
    desc: 'Slowly steers you to the same loudness every session, only while you talk.',
    toggle: 'agc.enabled',
    knobs: [
      { path: 'agc.target_lufs', label: 'Aim for', min: -30, max: -10, step: 1, unit: 'LUFS' },
      { path: 'agc.max_gain_db', label: 'Boost up to', min: 0, max: 18, step: 1, unit: 'dB' },
      { path: 'agc.max_cut_db', label: 'Cut up to', min: 0, max: 18, step: 1, unit: 'dB' },
    ],
  },
  {
    name: 'Limiter',
    desc: 'A hard ceiling, so a shout never clips. Best left on.',
    toggle: 'limiter.enabled',
    knobs: [
      { path: 'limiter.ceiling_dbtp', label: 'Ceiling', min: -12, max: 0, step: 0.5, unit: 'dBTP' },
      { path: 'limiter.release_ms', label: 'Release', min: 10, max: 500, step: 5, unit: 'ms' },
    ],
  },
  {
    name: 'Rest when quiet',
    desc: 'Lets the AI sleep while nobody talks, which saves most of its CPU use. It wakes up as you start speaking.',
    toggle: 'idle.enabled',
    knobs: [{ path: 'idle.after_ms', label: 'After', min: 500, max: 10000, step: 100, unit: 'ms' }],
  },
];

/** The Tone columns, low to high. `eq` bands only work while the EQ stage is on. */
export const BANDS = [
  { name: 'Boom', at: '150 Hz', path: 'eq.boom_db', eq: true },
  { name: 'Warmth', at: '180 Hz', path: 'tone.warmth_db' },
  { name: 'Mud', at: '300 Hz', path: 'eq.mud_db', eq: true },
  { name: 'Box', at: '800 Hz', path: 'eq.box_db', eq: true },
  { name: 'Harsh', at: '3.5 kHz', path: 'eq.harsh_db', eq: true },
  { name: 'Presence', at: '4 kHz', path: 'tone.presence_db' },
  { name: 'Air', at: '10 kHz', path: 'eq.air_db', eq: true },
];
