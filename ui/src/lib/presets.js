import { own, isOwn } from './own.svelte.js';

// How each preset looks and reads. The sound itself comes from the engine (dsp/params.rs).
const MIC = 'M12 3a3 3 0 00-3 3v5a3 3 0 006 0V6a3 3 0 00-3-3M6 11a6 6 0 0012 0M12 17v4';

export const LOOKS = {
  'my-mic': {
    name: 'My mic',
    icon: MIC,
    blurb: 'Built from your last scan, for this mic in this room.',
  },
  podcast: {
    name: 'Podcast',
    icon: 'M12 12v9M8.5 14.5a5 5 0 117 0M5.6 17a9 9 0 1112.8 0',
    blurb: 'A little more low end, and breaths turned down between lines.',
  },
  natural: {
    name: 'Natural',
    icon: 'M5 19C5 9 11 5 20 4c0 10-5 15-12 14M5 20c2-5 5-8 9-10',
    blurb: 'Takes the noise off and leaves almost everything else where you put it.',
  },
  gaming: {
    name: 'Gaming',
    icon: 'M7 8h10a5 5 0 010 10c-2 0-2.5-2-5-2s-3 2-5 2A5 5 0 017 8M8 11v4M6 13h4M16 12v.01M18 14v.01',
    blurb: 'Hardest on background noise, and lifted where speech is easiest to follow.',
  },
  streamer: {
    name: 'Streamer',
    icon: 'M3 7h12v10H3zM15 11l6-3v8l-6-3',
    blurb: 'Whispering or shouting, you land close to the same level.',
  },
  meeting: {
    name: 'Meeting',
    icon: 'M4 5h16v11H10l-5 4v-4H4z',
    blurb: 'Clear mids and less boom, so you are easy to follow on small speakers.',
  },
  off: {
    name: 'Off',
    icon: 'M12 3v8M6.5 7a8 8 0 1011 0',
    blurb: 'Cast passes your mic straight through, keyboard included.',
  },
};
/** The ready-made styles, without My mic and Off. */
export const READY = ['podcast', 'natural', 'gaming', 'streamer', 'meeting'];
/** For the user's own styles. */
export const ICONS = {
  star: 'M12 4l2.4 5 5.6.8-4 3.9 1 5.5-5-2.6-5 2.6 1-5.5-4-3.9 5.6-.8z',
  moon: 'M19 14a8 8 0 01-9-11 9 9 0 109 11',
  bolt: 'M13 3L5 14h6l-1 7 8-11h-6z',
  wave: 'M4 10v4M8 6v12M12 3v18M16 7v10M20 10v4',
  heart: 'M12 20C5 15 4 12 4 9a4 4 0 018-1 4 4 0 018 1c0 3-1 6-8 11',
  mic: MIC,
  podcast: LOOKS.podcast.icon,
  leaf: LOOKS.natural.icon,
  gamepad: LOOKS.gaming.icon,
  camera: LOOKS.streamer.icon,
  chat: LOOKS.meeting.icon,
};
const mine = (id) => own.styles.find((s) => s.id === id);
export const styleIcon = (id) => LOOKS[id]?.icon ?? ICONS[mine(id)?.icon] ?? ICONS.star;
export function summary(p) {
  if (!p) return '';
  const signed = (v) => `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v)} dB`;
  const noise = p.denoise.max_reduction_db;
  return `Noise ${noise <= 0 ? 'left in' : noise >= 60 ? 'cut to the maximum' : `down ${Math.round(noise)} dB`}, warmth ${signed(p.tone.warmth_db)}, presence ${signed(p.tone.presence_db)}.`;
}

/** A stored rule preset (built-in name or a file path) -> a preset id. */
export function specId(spec) {
  if (/my-mic\.json$/i.test(spec)) return 'my-mic';
  const saved = /(style-\d+)\.json$/i.exec(spec);
  if (saved) return saved[1].toLowerCase();
  return spec.toLowerCase();
}

export const presetName = (id) => LOOKS[id]?.name ?? mine(id)?.name ?? (isOwn(id) ? 'A deleted style' : id.split(/[\\/]/).pop());

const APPS = {
  'discord.exe': ['Discord', '#5b4be0'],
  'obs64.exe': ['OBS Studio', '#1f1730'],
  'zoom.exe': ['Zoom', '#2f6fd6'],
  'ms-teams.exe': ['Teams', '#4a52b8'],
  'slack.exe': ['Slack', '#6b2a6f'],
  'chrome.exe': ['Chrome', '#2d7d57'],
  'msedge.exe': ['Edge', '#1b7fa8'],
  'firefox.exe': ['Firefox', '#b8522a'],
  'steam.exe': ['Steam', '#23405f'],
};
// The names Windows gave for apps we don't know by heart: a rule only keeps the program's file name.
let names = {};
try {
  names = JSON.parse(localStorage.getItem('cast.apps')) ?? {};
} catch {
  /* none yet */
}
export function rememberApp(exe, name) {
  names[exe.toLowerCase()] = name;
  try {
    localStorage.setItem('cast.apps', JSON.stringify(names));
  } catch {
    /* only the nicer name is lost */
  }
}
export function appLook(exe, given) {
  const key = exe.toLowerCase();
  const [name, color] = APPS[key] ?? [given ?? names[key] ?? exe.replace(/\.exe$/i, ''), '#5a3a92'];
  return { name, color, letter: name[0]?.toUpperCase() ?? '?' };
}
