// After a scan: what it says about the mic in plain words, and the styles each "vibe" offers. A style is
// the scan's own result (level, noise, tone fixes for this mic) with a character on top.

const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));

/** eq values are added to the scan's fixes; everything else replaces what is there. */
function shape(scan, { eq = {}, ...rest }) {
  const p = structuredClone(scan);
  p.intensity = 'balanced';
  for (const [stage, values] of Object.entries(rest)) Object.assign(p[stage], values);
  for (const [band, db] of Object.entries(eq)) {
    p.eq.enabled = true;
    p.eq[band] = clamp(p.eq[band] + db, -6, 6);
  }
  return p;
}
const tone = (warmth_db, presence_db) => ({ warmth_db, presence_db });
const squeeze = (ratio, makeup_db) => ({ enabled: true, ratio, makeup_db });
const level = (target_lufs) => ({ enabled: true, target_lufs });
const breath = (enabled) => ({ enabled });
const off = { enabled: false };
// At least this much noise removal; more if the scan asked for it.
const noise = (scan, db) => ({ max_reduction_db: Math.max(scan.denoise.max_reduction_db, db) });

export const VIBES = {
  warm: {
    name: 'Warm and close',
    text: 'Like a late-night radio host.',
    icon: 'moon',
    styles: [
      { name: 'Fireside', text: 'Full and dark, soft edges', make: () => ({ tone: tone(5, -2), eq: { boom_db: 2, harsh_db: -3, air_db: -3 }, compressor: squeeze(3, 3), agc: level(-16), breath: breath(true) }) },
      { name: 'Radio', text: 'Deep, sharp and very even', make: () => ({ tone: tone(5, 5), eq: { boom_db: 2, mud_db: -4, box_db: -3 }, compressor: squeeze(6, 4), agc: level(-14), breath: breath(true) }) },
      { name: 'Soft', text: 'Light and gentle, for quiet talkers', make: () => ({ tone: tone(1.5, -1), eq: { air_db: 2 }, compressor: squeeze(2, 3), agc: { ...level(-18), max_gain_db: 12 }, breath: breath(false) }) },
    ],
  },
  clear: {
    name: 'Clear and crisp',
    text: 'Every word is easy to follow.',
    icon: 'bolt',
    styles: [
      { name: 'Bright', text: 'Sparkle and detail on top', make: () => ({ tone: tone(-1, 3), eq: { mud_db: -2, air_db: 5 }, compressor: squeeze(3, 3), agc: level(-16), breath: breath(true) }) },
      { name: 'Callout', text: 'Thin and sharp, cuts through game sound', make: (s) => ({ denoise: noise(s, 45), expander: { enabled: true, range_db: 12 }, tone: tone(-6, 6), eq: { boom_db: -5, mud_db: -3, air_db: -3 }, compressor: squeeze(5, 3), agc: level(-16), breath: breath(false) }) },
      { name: 'Meeting room', text: 'Even and easy on small speakers', make: () => ({ tone: tone(-1, 1.5), eq: { boom_db: -2, box_db: 2, air_db: -2 }, compressor: squeeze(3.5, 3), agc: level(-18), breath: breath(true) }) },
    ],
  },
  real: {
    name: 'Just me, but clean',
    text: 'Your own voice without the noise.',
    icon: 'leaf',
    styles: [
      { name: 'Untouched', text: 'Noise off, nothing else', make: () => ({ tone: tone(0, 0), eq: {}, expander: off, plosive: off, deesser: off, compressor: off, agc: off, breath: off }) },
      { name: 'Fuller', text: 'Clean, with more body', make: () => ({ tone: tone(4.5, -1), eq: { boom_db: 1, air_db: -1 }, compressor: squeeze(2.5, 2), agc: level(-18), breath: breath(false) }) },
      { name: 'Clearer', text: 'Clean, with more detail', make: () => ({ tone: tone(-2, 4), eq: { mud_db: -2, air_db: 2 }, compressor: squeeze(2.5, 2.5), agc: level(-18), breath: breath(true) }) },
    ],
  },
  loud: {
    name: 'Loud and lively',
    text: 'Big energy that stays even.',
    icon: 'wave',
    styles: [
      { name: 'Hype', text: 'Loud and bright', make: () => ({ tone: tone(1, 5), eq: { air_db: 4 }, compressor: squeeze(6, 4), agc: level(-14), breath: breath(true) }) },
      { name: 'Arena', text: 'Hard and forward, least background', make: (s) => ({ denoise: noise(s, 60), expander: { enabled: true, range_db: 15 }, tone: tone(-5, 4), eq: { boom_db: -3, box_db: 3, air_db: -3 }, compressor: squeeze(5, 4), agc: level(-14), breath: breath(false) }) },
      { name: 'Punch', text: 'Big low end, quick words', make: () => ({ tone: tone(6, 1), eq: { boom_db: 3, box_db: -3 }, compressor: { ...squeeze(4, 4), attack_ms: 15 }, agc: level(-14), breath: breath(true) }) },
    ],
  },
};

/** The three styles of a vibe, fitted to this scan. */
export function stylesFor(vibe, report) {
  return VIBES[vibe].styles.map(({ name, text, make }) => {
    const params = shape(report.params, make(report.params));
    if (name === 'Untouched') Object.assign(params.eq, { enabled: false });
    // The mic has nothing up there to lift: it would only bring up hiss.
    if (report.band_limited) params.eq.air_db = Math.min(params.eq.air_db, 0);
    return { name, text, params, icon: VIBES[vibe].icon };
  });
}

/** An honest warning about a vibe on this mic, if there is one. */
export function caution(vibe, report) {
  if (vibe === 'loud' && report.grades.room > 'B') return 'Your room echo will be easier to hear with this one.';
  if (vibe === 'loud' && report.snr_db < 20) return 'Your background noise will be easier to hear with this one.';
  if (vibe === 'clear' && report.band_limited) return 'Your mic cuts off the highest sounds, so this will be milder.';
  return '';
}

/** Where "I'm not sure" starts: [vibe, style]. */
export function suggest(report) {
  if (report.snr_db < 20 || report.grades.room > 'B') return ['real', 1];
  if (report.band_limited) return ['warm', 0];
  return ['real', 0];
}

/** What the scan found: { verdict, good, bad }, each fact as [grade, what, detail]. */
export function findings(report) {
  const g = report.grades;
  const good = [];
  const bad = [];
  const fact = (grade, yes, no) => grade && (grade <= 'B' ? good : bad).push([grade, ...(grade <= 'B' ? yes : no)]);
  const khz = (report.bandwidth_hz / 1000).toFixed(1);
  const snr = Math.round(report.snr_db);
  const echo = report.reverb_s?.toFixed(1);
  const peak = Math.round(report.speech_peak_dbfs);
  const gain = report.params.input_gain_db;
  const fixed = gain >= 1 ? `Cast raises it by ${gain} dB` : gain <= -1 ? `Cast lowers it by ${-gain} dB` : '';
  fact(g.mic, ['Full, clear voice', `It hears up to ${khz} kHz`], ['Cuts off the top of your voice', `It stops at about ${khz} kHz`]);
  fact(g.noise, ['Quiet background', `You are ${snr} dB louder than your room`], ['Noisy background', `You are only ${snr} dB louder than it. Cast turns it down`]);
  fact(g.room, ['Little echo', `About ${echo} seconds`], ['Echo from the room', `About ${echo} seconds. Cast can't fully remove it`]);
  fact(g.tone, ['Balanced tone', 'Close to typical speech'], ['Uneven tone', 'Cast corrects part of it']);
  fact(
    g.level,
    ['Good level', `Peaks at ${peak} dB`],
    report.clipping ? ['Too loud, so it distorts', 'Turn the mic down in Windows'] : [peak > -12 ? 'High level' : 'Low level', `Peaks at ${peak} dB. ${fixed}`],
  );
  if (report.hum_hz) bad.push(['', 'Electrical hum', 'Cast filters it out']);
  if (report.rumble) bad.push(['', 'Low rumble', 'Cast filters it out']);

  const mic = g.mic <= 'B' ? 'A good mic' : 'A basic mic';
  const worst = [['noise', 'in a noisy room'], ['room', 'in an echoey room']].filter(([k]) => g[k] > 'B').sort((a, b) => (g[a[0]] < g[b[0]] ? 1 : -1))[0];
  return { verdict: `${mic} ${worst ? worst[1] : 'in a good room'}`, good, bad };
}
