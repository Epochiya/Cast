// The first-launch opening: a black hole whose ring becomes the Live ring. Drawn with WebGL2 and played
// with Web Audio, both from code: no picture, video or sound files. Design: the creative director's mockup.
// Hash functions adapted from "Hash without Sine" (c) 2014 David Hoskins, and the Catmull-Rom filter from
// MJP (c) 2019. Both MIT; full text in THIRD_PARTY_LICENSES.txt.

// The whole intro in seconds. Picture and sound both read these.
const PULL = 3.6, GAP = 5.8, BOOM = 6.2, NAME = 7, TURN = 10.2, LAND = 12.5, END = 13.6;
const NOTES = [[.25, 440], [.8, 659.3], [1.35, 523.3], [1.9, 784], [2.45, 698.5], [3, 880], [3.55, 659.3], [4.1, 987.8], [4.5, 880], [4.85, 1046.5], [5.15, 1174.7], [5.4, 1318.5]];

// ---------------- sound: made in code, no audio files ----------------
function score(ctx, t0) {
  const out = ctx.createGain(); out.gain.value = .8;
  const lim = ctx.createDynamicsCompressor(); lim.threshold.value = -10; lim.ratio.value = 12; lim.attack.value = .002; lim.release.value = .18;
  out.connect(lim); const vol = ctx.createGain(); vol.gain.value = .72; lim.connect(vol);
  const top = ctx.createWaveShaper(), c = new Float32Array(2049); for (let i = 0; i < 2049; i++) { const x = i / 1024 - 1, a = Math.abs(x); c[i] = Math.sign(x) * (a < .6 ? a : .6 + .25 * Math.tanh((a - .6) / .25)); } top.curve = c; vol.connect(top); top.connect(ctx.destination); // never above 0.85, so it can't crackle
  const at = (t) => t0 + t;
  let seed = 7; const rnd = () => (seed = (seed * 16807) % 2147483647) / 2147483647 * 2 - 1;
  const noise = ctx.createBuffer(1, ctx.sampleRate * 3, ctx.sampleRate); { const d = noise.getChannelData(0); for (let i = 0; i < d.length; i++) d[i] = rnd(); }
  const verb = (secs) => { const b = ctx.createBuffer(2, ctx.sampleRate * secs, ctx.sampleRate); for (let c = 0; c < 2; c++) { const d = b.getChannelData(c); let lp = 0; for (let i = 0; i < d.length; i++) { const x = i / d.length; lp += (rnd() - lp) * (.7 - .6 * x); d[i] = lp * (1 - x) ** 3; } } const n = ctx.createConvolver(); n.buffer = b; return n; };
  const gain = (v, to) => { const g = ctx.createGain(); g.gain.value = v; g.connect(to); return g; };
  const osc = (type, f, a, b, to, det = 0) => { const o = ctx.createOscillator(); o.type = type; o.frequency.value = f; o.detune.value = det; o.connect(to); o.start(at(a)); o.stop(at(b)); return o; };
  const filt = (type, f, q, to) => { const n = ctx.createBiquadFilter(); n.type = type; n.frequency.value = f; n.Q.value = q; n.connect(to); return n; };
  const env = (g, pts) => { g.gain.setValueAtTime(pts[0][1], at(pts[0][0])); for (const [t, v, exp] of pts.slice(1)) exp ? g.gain.exponentialRampToValueAtTime(Math.max(v, .0001), at(t)) : g.gain.linearRampToValueAtTime(v, at(t)); };
  const drive = (k, to) => { const w = ctx.createWaveShaper(), c = new Float32Array(1025); for (let i = 0; i < 1025; i++) c[i] = Math.tanh((i / 512 - 1) * k); w.curve = c; w.oversample = '4x'; w.connect(to); return w; };

  // 1. Soft part. One bus, so all of it, echo too, is cut to true silence just before the boom.
  const soft = gain(1, out); env(soft, [[0, 1], [GAP - .03, 1], [GAP + .05, 0]]);
  const softVerb = verb(3); softVerb.connect(gain(.9, soft));
  const padF = filt('lowpass', 420, .8, soft); padF.connect(softVerb);
  padF.frequency.setValueAtTime(420, at(0)); padF.frequency.linearRampToValueAtTime(900, at(PULL)); padF.frequency.exponentialRampToValueAtTime(5200, at(GAP));
  const pipes = ctx.createPeriodicWave(new Float32Array(17), Float32Array.from([0, 1, .62, .34, .3, .05, .16, .02, .14, 0, .03, 0, .05, 0, 0, 0, .04]));
  const chord = (fs, a, b, v, to) => fs.forEach((f, i) => { for (const d of [-7, 6]) { const p = ctx.createStereoPanner(); p.pan.value = (i % 2 ? 1 : -1) * .5 * Math.sign(d); p.connect(to); const g = gain(0, p); env(g, [[a, 0], [a + 1.1, v * 1.5], [b - .5, v * 1.5], [b, 0]]); osc('sine', f, a, b, g, d).setPeriodicWave(pipes); } });
  chord([110, 164.8, 246.9, 261.6, 392], 0, 2.7, .05, padF); chord([87.3, 130.8, 220, 329.6, 392], 2.1, GAP + .1, .06, padF);
  for (const [t, f] of NOTES) { const g = gain(0, soft); g.connect(softVerb); env(g, [[t, 0], [t + .008, .13], [t + 1.5, .0001, 1]]); osc('sine', f, t, t + 1.6, g); const h = gain(.25, g); osc('sine', f * 2.005, t, t + 1.6, h); }
  // 2. The pull: rising air, a rising tone.
  { const g = gain(0, soft), f = filt('bandpass', 300, 1.4, g); f.frequency.setValueAtTime(250, at(PULL)); f.frequency.exponentialRampToValueAtTime(7500, at(GAP)); env(g, [[PULL, .001], [GAP, .5, 1]]); const n = ctx.createBufferSource(); n.buffer = noise; n.loop = true; n.connect(f); n.start(at(PULL)); n.stop(at(GAP + .1));
    const r = gain(0, padF); env(r, [[PULL, .001], [GAP, .14, 1]]); for (const d of [-11, 0, 12]) { const o = osc('sawtooth', 110, PULL, GAP + .1, r, d); o.frequency.setValueAtTime(110, at(PULL)); o.frequency.exponentialRampToValueAtTime(880, at(GAP)); } }
  const thump = (t, v, to, top = 130, low = 42, len = .4) => { const g = gain(0, to); env(g, [[t, 0], [t + .004, v], [t + len, .0001, 1]]); const o = osc('sine', top, t, t + len + .02, g); o.frequency.setValueAtTime(top, at(t)); o.frequency.exponentialRampToValueAtTime(low, at(t + len * .35)); };
  // 3. One boom, and one long bass note that sinks away under the name.
  const big = verb(3.6), bigIn = gain(.55, big); big.connect(gain(.8, out));
  const dist = drive(3.2, gain(.5, out));
  thump(BOOM, 1, dist, 190, 31, 3); thump(BOOM, .9, out, 150, 34, 2.4);
  { const g = gain(0, out); g.connect(bigIn); const f = filt('lowpass', 9000, .5, g); f.frequency.setValueAtTime(9000, at(BOOM)); f.frequency.exponentialRampToValueAtTime(140, at(BOOM + 1.8)); env(g, [[BOOM, 0], [BOOM + .003, .85], [BOOM + 2.2, .0001, 1]]); const n = ctx.createBufferSource(); n.buffer = noise; n.connect(f); n.start(at(BOOM)); n.stop(at(BOOM + 2.3)); }
  { const g = gain(0, out); g.connect(gain(.16, bigIn)); env(g, [[BOOM, 0], [BOOM + .05, .34], [BOOM + 1.2, .26], [BOOM + 3.6, .0001, 1]]);
    const lp = filt('lowpass', 1900, 2.2, g); lp.frequency.setValueAtTime(1900, at(BOOM)); lp.frequency.exponentialRampToValueAtTime(110, at(BOOM + 3));
    const m = gain(.3, drive(4, lp)); osc('sawtooth', 55, BOOM, BOOM + 3.7, m, -9); osc('sawtooth', 55, BOOM, BOOM + 3.7, m, 8); osc('square', 27.5, BOOM, BOOM + 3.7, m); }
  // The name: high glassy notes that arrive one after another as the letters weave together.
  { const f = filt('highpass', 500, .5, out); f.connect(bigIn); [[0, 880], [.28, 1318.5], [.56, 987.8], [.84, 1568], [1.15, 1318.5], [1.5, 1975.5]].forEach(([d, n], i) => { const p = ctx.createStereoPanner(); p.pan.value = -.6 + i * .24; p.connect(f); const g = gain(0, p), t = NAME + .1 + d; env(g, [[t, 0], [t + .012, .055], [t + 2.2, .0001, 1]]); osc('sine', n, t, t + 2.3, g); osc('sine', n * 2.003, t, t + 2.3, gain(.3, g)); }); }
  // 4. Coming home: a warm chord, and one clear bell as the Live ring lights up.
  const homeF = filt('lowpass', 1500, .6, out); homeF.connect(bigIn);
  chord([87.3, 130.8, 220, 329.6, 392], NAME, TURN + .6, .026, homeF); // warm air under the name
  chord([65.4, 130.8, 196, 293.7, 329.6, 493.9], TURN - .3, END + 1.6, .034, homeF);
  for (const [t, f, v] of [[TURN + .3, 784, .07], [TURN + .85, 987.8, .07], [TURN + 1.4, 1174.7, .08], [LAND, 1568, .15], [LAND + .02, 784, .12]]) { const g = gain(0, out); g.connect(bigIn); env(g, [[t, 0], [t + .006, v], [t + 1.9, .0001, 1]]); osc('sine', f, t, t + 2, g); osc('sine', f * 2.01, t, t + 2, gain(.2, g)); }
  return vol;
}

// ---------------- picture ----------------
const FULL = `#version 300 es
void main(){ vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2); gl_Position = vec4(p * 2. - 1., 0, 1); }`;
const HEAD = `#version 300 es
precision highp float;
`;
// Real light bending: every pixel is a ray marched past the hole, so the ring over the top is not drawn, it happens.
const HOLE = HEAD + `
uniform vec2 C, J; uniform float S, T, el, az, roll, rOut, lum, jet, white, dotL, fade, AA; out vec4 o;
float h31(vec3 p){ p = fract(p * .1031); p += dot(p, p.zyx + 31.32); return fract((p.x + p.y) * p.z); }
float n3(vec3 p){ vec3 i = floor(p), f = fract(p); f = f*f*(3.-2.*f); vec2 e = vec2(0,1);
  return mix(mix(mix(h31(i), h31(i+e.yxx), f.x), mix(h31(i+e.xyx), h31(i+e.yyx), f.x), f.y), mix(mix(h31(i+e.xxy), h31(i+e.yxy), f.x), mix(h31(i+e.xyy), h31(i+e.yyy), f.x), f.y), f.z); }
const float D = 14.;
vec4 disc(vec3 q, vec3 v, float back){
  float r = length(q.xz); if (r < 2.4 || r > rOut) return vec4(0);
  float a = atan(q.z, q.x), b = a + 3.4 * pow(r, -1.5) * T + 5. / r;
  vec2 c = vec2(cos(b), sin(b));
  float wob = n3(vec3(c * 1.1, r * .45)) + .35 * n3(vec3(c * 2.7, r * 1.4 + 9.));
  float big = n3(vec3(c * 1.5, r * 1.1 - T * .1)), mid2 = n3(vec3(c * 1.2, r * 4.2 + wob * 3.));
  // four sizes of filament, each finer than the last; the finest fade where they would only shimmer
  float f1 = n3(vec3(c * 1.7, r * 8. + wob * 6.)), f2 = n3(vec3(c * 2.6, r * 19. + wob * 11.)), f3 = n3(vec3(c * 3.4, r * 43. + wob * 20.)), f4 = n3(vec3(c * 5., r * 90. + wob * 34.));
  float fine = f1 * .44 + f2 * .28 + mix(f3, .5, back * .7) * .17 + mix(f4, .5, max(back, smoothstep(5., 8., r) * .5)) * .11;
  float silk = smoothstep(.22, .86, fine); silk = silk * silk * 1.7 + .7 * pow(1. - abs(2. * f1 - 1.), 6.) * f2;
  float e = smoothstep(2.4, 2.75, r) * pow(smoothstep(rOut, mix(3., rOut, .25), r), 1.5);
  float x = clamp((r - 2.6) / 5.8, 0., 1.), heat = exp(-(r - 2.55) * 1.15);
  vec3 col = mix(vec3(.17, .025, .6), vec3(.4, .11, 1.1), smoothstep(1., .25, x));
  col = mix(col, vec3(.82, .22, .95), .4 * smoothstep(.5, .85, big) * smoothstep(.08, .4, x) * (1. - x));
  col = mix(col, vec3(1.02, .84, 1.28), heat);
  float dop = 1. - .2 * dot(normalize(vec3(q.z, 0, -q.x)), normalize(v));
  float gap = 1. - .55 * smoothstep(.52, .8, mid2) * smoothstep(.05, .3, x); // darker lanes between the rings
  float den = e * gap * (.12 + .4 * big * big + 1.35 * silk);
  col = mix(col * den * (.62 + 6.5 * heat * heat + 1.6 * heat) * pow(dop, 2.5), vec3(1.5, 1.4, 1.7) * e, white);
  return vec4(col * lum, clamp(den * (.62 + .5 * heat), 0., .96) * (1. - white) + e * white);
}
vec3 look(vec2 px, float seed){
  vec2 u = (px - C) / max(S, 1.); float cr = cos(roll), sr = sin(roll); u = mat2(cr, -sr, sr, cr) * u;
  vec3 cam = D * vec3(cos(el) * sin(az), sin(el), cos(el) * cos(az)), f = -normalize(cam), R = normalize(cross(f, vec3(0,1,0))), U = cross(R, f);
  vec3 v = normalize(u.x * R + u.y * U + 1.7 * f), p = cam, col = vec3(0); float tr = 1., hit = 0., seen = -1.;
  vec3 H = cross(p, v); float h2 = dot(H, H), b = sqrt(h2), far = rOut + 3.;
  if (S > 2. && b < far) {
    p += v * max(0., D - far - 1.);
    float j = h31(vec3(px, seed));
    for (int i = 0; i < 230; i++) {
      float r2 = dot(p, p), r = sqrt(r2);
      if (r < 1.02) { seen = tr; tr = 0.; break; }
      if (r > far + 1. && dot(p, v) > 0.) break;
      float dt = clamp(r * (r < 3.2 ? .05 : .09), .035, .7) * (i == 0 ? j : 1.);
      if (p.y * v.y < 0.) dt = min(dt, abs(p.y) / max(abs(v.y), 1e-4) + .012);
      v -= 1.5 * h2 * p / (r2 * r2 * r) * dt; vec3 q = p + v * dt;
      if (q.y * p.y < 0.) {
        vec3 at = mix(p, q, p.y / (p.y - q.y)); vec4 d = disc(at, v, hit > 0. ? 1. : smoothstep(.5, -3., dot(at, cam) / D));
        if (hit > 0.) d *= 1. - white; if (hit > 1.5) d = vec4(0); hit += 1.; col += tr * d.rgb; tr *= 1. - d.a; if (tr < .015) break;
      }
      float rc = length(p.xz), ay = abs(p.y);
      // light hanging in the gas just above and below the disc
      col += tr * dt * lum * (1. - white) * (vec3(.2, .05, .58) * .085 * exp(-ay * 2.4) + vec3(.6, .4, 1.1) * .12 * exp(-ay * 7. - (rc - 2.6) * .9)) * smoothstep(2.2, 3.2, rc) * smoothstep(rOut, 3., rc);
      if (jet > .01) col += tr * dt * jet * vec3(.75, .45, 1.5) * exp(-rc * rc * (16. / (1. + ay * .35))) * smoothstep(.9, 2., ay) * smoothstep(far, far * .35, ay) * (.5 + n3(vec3(p.xz * 3., p.y * 1.2 - sign(p.y) * T * 9.)));
      p = q;
    }
  }
  float ph = (b - 2.605) / .028; if (S > 2.) col += (seen < 0. ? tr : seen) * lum * (1. - white) * vec3(.95, .74, 1.35) * .85 * exp(-ph * ph);
  vec3 w = normalize(v); // where this ray ends up looking after the hole has bent it
  float d1 = n3(w * 3.1 + 7.), d2 = n3(w * 7.3 + d1 * 2.), d3 = n3(w * 17. + d2 * 2.);
  float dust = smoothstep(.32, .95, d1 * .55 + d2 * .3 + d3 * .15);
  col += tr * fade * dust * (vec3(.02, .005, .06) + vec3(.035, .005, .05) * d2) * dust;
  return any(isnan(col)) || any(isinf(col)) ? vec3(0) : col;
}
void main(){
  vec3 col = look(gl_FragCoord.xy + J + (AA > 1.5 ? vec2(-.25, -.25) : vec2(0)), 1.);
  if (AA > 1.5) col = .5 * (col + look(gl_FragCoord.xy + J + vec2(.25, .25), 2.));
  vec2 g = (gl_FragCoord.xy - C) / (S0_ * 1.); float gl = dot(g, g);
  col += dotL * vec3(1.2, .8, 2.) * .00006 / (gl + .00004);
  o = vec4(clamp(col, 0., 40.), 1);
}`.replace('uniform vec2 C, J;', 'uniform vec2 C, J; uniform float S0_;');
// Threads: a voice as tangled strings, then pulled in, then thrown out.
const THREAD = `#version 300 es
precision highp float; uniform highp sampler2D L;
uniform vec2 C, R; uniform float S0_, T, k, tb, amp, W, hole, name, gone; out float side, al; out vec3 tint;
float h(float n){ return fract(sin(n * 12.9898 + 4.1) * 43758.5453); }
float A;
vec2 letter(float s, float st){ float x = s * 255., i = floor(x); return mix(texelFetch(L, ivec2(int(i), int(st)), 0).xy, texelFetch(L, ivec2(int(min(i + 1., 255.)), int(st)), 0).xy, x - i); }
// Each stroke of the name is a bundle of loose threads that tightens into a line.
vec2 word(float s, float id){
  float st = mod(id, 6.), a = h(id + 3.), b = h(id + 61.), c = h(id + 127.), d = h(id + 189.);
  vec2 p = letter(s, st);
  float f = smoothstep(0., 1., clamp((name - (p.x + .5) * .45 - a * .35 - s * .12) / 1.05, 0., 1.)), u = 1. - f, loose = u * u;
  vec2 way = vec2((b - .5) * 2.6 + 1.5 * (s - .5) * u + .25 * sin(s * 2.4 + c * 6.28 + T * .5), .5 * (d - .1) + .13 * sin(s * 3. + a * 6.28 + T * .6));
  p = mix(p, vec2(0, -.42) + way * .8, loose);
  float hair = step(.72, c); // a few threads never settle completely, so the name stays alive
  p += (.0016 + .0042 * hair) * vec2(sin(s * 14. + a * 40. + T * 1.3), cos(s * 11. + b * 40. + T * 1.1));
  // at the end the hole takes the name too
  float g = smoothstep(a * .25, a * .25 + .75, gone + (.5 - abs(p.x)) * .0), r = length(p), an = atan(p.y, p.x), rim = smoothstep(hole * 1.02, hole * 1.2, r * pow(1. - g, 1.5));
  an -= g * g * (1.5 / (r * (1. - g * .75) + .25)); r *= pow(1. - g, 1.5);
  A = 1.15 * rim * (1. - .82 * hair) * mix(.3 * smoothstep(0., .5, name - a * .3), 1., f * f) * (1. - smoothstep(.55, .98, g)) * smoothstep(0., .012, s) * smoothstep(1., .988, s);
  return r * vec2(cos(an), sin(an));
}
vec2 pos(float s, float id){
  if (name >= 0.) return word(s, id);
  float a = h(id), b = h(id + 57.), c = h(id + 113.), d = h(id + 171.), as = R.x / R.y;
  if (tb < 0.) {
    float e = exp(-pow((s - .5) * 3.1, 2.));
    vec2 p = vec2((s - .5) * 2.5 * as, 0);
    p.y = e * amp * (.25 + .75 * b) * (.62 * sin(s * (7. + 9. * a) + b * 6.28 + T * (.35 + .5 * c)) + .3 * sin(s * (19. + 22. * d) - T * (.7 + a) + c * 6.28));
    p.x += e * (.42 * sin(s * (12. + 15. * c) + T * .5 + d * 6.28) + .1 * sin(s * 41. + a * 6.28 - T));
    float kk = smoothstep(a * .4, a * .4 + .6, k), r = length(p), an = atan(p.y, p.x);
    an -= kk * kk * (2.6 / (r * (1. - kk * .8) + .22)); r *= pow(1. - kk, 1.6);
    A = smoothstep(s * 1.5 + a * .5, s * 1.5 + a * .5 + .9, T) * (.3 + .9 * e) * smoothstep(.0, .14, r) * (1. + 1.4 * kk);
    return r * vec2(cos(an), sin(an) * mix(1., .55, kk));
  }
  float an = id * 2.39996 + .5 * a, L = .5 + 2.1 * a * a, hd = 1. - exp(-tb * (1.6 + 2.2 * b)), r = L * hd * mix(.25, 1., s) + .1;
  an += .55 * sin(s * (4. + 9. * c) + d * 6.28 + tb * 1.5) * s - tb * .28 / (r + .35) - s * .5;
  A = 5. * exp(-tb * (1.3 + b)) * smoothstep(0., .25, s) * smoothstep(1., .8, s);
  return r * vec2(cos(an), sin(an) * .8);
}
void main(){
  float s = float(gl_VertexID >> 1) / 219., id = float(gl_InstanceID); side = float(gl_VertexID & 1) * 2. - 1.;
  vec2 q = pos(min(s + .003, 1.), id), p0 = pos(max(s - .003, 0.), id), p = pos(s, id), t = q - p0; t = length(t) > 1e-6 ? normalize(t) : vec2(1, 0); if (any(isnan(p)) || any(isnan(t))) { p = vec2(9.); t = vec2(1, 0); A = 0.; }
  float w = W * (.7 + 1.5 * h(id + 9.)), x = h(id + 31.);
  al = A * (name >= 0. ? 1. : tb < 0. ? .62 : smoothstep(hole * .9, hole * 1.15, length(p))) * (.35 + .65 * h(id + 77.)); tint = x < .5 ? vec3(.42, .16, 1.2) : x < .82 ? vec3(.8, .6, 1.3) : vec3(1.05, .2, .85); if (name >= 0.) tint = mix(tint, vec3(1.02, .9, 1.35), .82);
  gl_Position = vec4((C + p * S0_ + vec2(-t.y, t.x) * side * w) / R * 2. - 1., 0, 1);
}`;
const THREADF = HEAD + `in float side, al; in vec3 tint; out vec4 o; void main(){ float g = exp(-side * side * 5.); o = vec4(tint * g * al * .55, 1); }`;
const SPARK = `#version 300 es
precision highp float;
uniform vec2 C, R; uniform float S0_, tb, W, hole; out float al; out vec3 tint;
float h(float n){ return fract(sin(n * 78.233 + 1.7) * 43758.5453); }
void main(){ float i = float(gl_VertexID), a = h(i), b = h(i + .37), c = h(i + .71);
  float r = (.15 + 2.4 * a * a) * (1. - exp(-tb * (1. + 2. * b))) + .02, an = c * 6.2832 - tb * .35 / (r + .3);
  al = 6. * exp(-tb * (.75 + 1.1 * b)) * (.6 + .4 * sin(tb * (9. + 14. * c) + a * 40.)); tint = mix(vec3(.6, .25, 1.3), vec3(1.1, .9, 1.3), step(.7, b));
  al *= smoothstep(hole * .9, hole * 1.15, r); gl_PointSize = W * (1.2 + 3. * c * c); gl_Position = vec4((C + r * vec2(cos(an), sin(an) * .85) * S0_) / R * 2. - 1., 0, 1); }`;
const SPARKF = HEAD + `in float al; in vec3 tint; out vec4 o; void main(){ vec2 d = gl_PointCoord * 2. - 1.; o = vec4(tint * al * exp(-dot(d, d) * 4.), 1); }`;
const DOWN = HEAD + `uniform sampler2D X; uniform vec2 px; uniform float knee; out vec4 o; void main(){ vec2 u = gl_FragCoord.xy * px; vec2 d = px * .5; o = .25 * (texture(X, u + d) + texture(X, u - d) + texture(X, u + vec2(d.x, -d.y)) + texture(X, u + vec2(-d.x, d.y))); float m = max(o.r, max(o.g, o.b)); o.rgb *= smoothstep(0., knee, m); }`;
// Scales the hole up (Catmull-Rom, so neither blurred nor blocky) and adds it to the last frame, moved to
// where the hole is now.
const GROW = HEAD + `uniform sampler2D X, Y; uniform vec2 C, C0, R, J, st; uniform float S, S1, keep; out vec4 o;
vec3 cr(sampler2D t, vec2 q, vec2 st){ vec2 c = floor(q - .5) + .5, f = q - c, a = f * (-.5 + f * (1. - .5 * f)), b = 1. + f * f * (-2.5 + 1.5 * f), d = f * (.5 + f * (2. - 1.5 * f)), e = f * f * (-.5 + .5 * f), m = b + d;
  vec2 x0 = (c - 1.) * st, x1 = (c + d / m) * st, x2 = (c + 2.) * st;
  vec3 s = texture(t, vec2(x1.x, x0.y)).rgb * m.x * a.y + texture(t, vec2(x0.x, x1.y)).rgb * a.x * m.y + texture(t, x1).rgb * m.x * m.y + texture(t, vec2(x2.x, x1.y)).rgb * e.x * m.y + texture(t, vec2(x1.x, x2.y)).rgb * m.x * e.y;
  return max(s / (m.x * m.y + (a.x + e.x) * m.y + m.x * (a.y + e.y)), 0.); }
vec3 sq(vec3 c){ return c / (1. + max(c.r, max(c.g, c.b))); } // so single bright points don't sparkle
void main(){ vec2 p = gl_FragCoord.xy, h = C0 + (p - C) * S1 / S; vec3 c = sq(cr(X, p / R / st - J, st));
  if (keep > 0. && all(greaterThan(h, vec2(0))) && all(lessThan(h, R))) c = mix(c, sq(cr(Y, h, 1. / R)), keep);
  o = vec4(c / max(1. - max(c.r, max(c.g, c.b)), .02), 1); }`;
const UP = HEAD + `uniform sampler2D X; uniform vec2 px, st; out vec4 o; void main(){ vec2 u = gl_FragCoord.xy * px; vec4 c = 4. * texture(X, u); for (int i = -1; i < 2; i++) for (int j = -1; j < 2; j++) if (i != 0 || j != 0) c += (i == 0 || j == 0 ? 2. : 1.) * texture(X, u + vec2(i, j) * st); o = c / 16.; }`;
const FINAL = HEAD + `uniform sampler2D X, B, Z; uniform vec2 R, C; uniform float bar, st, S0_, T, flash, wave, wAmp, ca, bl; out vec4 o;
float h(vec2 p){ vec3 q = fract(vec3(p.xyx) * .1031); q += dot(q, q.yzx + 33.33); return fract((q.x + q.y) * q.z); }
void main(){ vec2 d = gl_FragCoord.xy - C; float r = length(d) / S0_; vec2 n = d / max(length(d), 1.);
  float w = (r - wave) * 9.; vec2 off = n * wAmp * w * exp(-w * w) * S0_, u = (gl_FragCoord.xy - off) / R, c = n * r * ca * S0_ / R;
  vec3 col = vec3(texture(X, u + c).r, texture(X, u).g, texture(X, u - c).b) + bl * vec3(texture(B, u + c * 2.).r, texture(B, u).g, texture(B, u - c * 2.).b);
  vec3 sk = vec3(0); for (int i = -8; i <= 8; i++) { float x = float(i) / 8.; sk += texture(Z, u + vec2(x * .34, 0)).rgb * exp(-x * x * 3.5); }
  col += st * sk * vec3(.5, .4, 1.1);
  col += vec3(.5, .3, 1.) * wAmp * 5. * exp(-w * w * 5.) + flash * (vec3(5., 3.4, 7.) * exp(-r * 3.2) + vec3(.32, .12, .75) * exp(-r * .7));
  float m = max(col.r, max(col.g, col.b)) + 1e-5; vec3 hue = col / m; float l = 1. - exp(-m * 1.15); col = mix(1. - exp(-col * 1.15), hue * l, .6); col = mix(col, vec3(1), .55 * smoothstep(2., 7., m)); col *= 1. - .22 * smoothstep(.8, 2.2, r);
  float ed = min(gl_FragCoord.y, R.y - gl_FragCoord.y); col *= smoothstep(bar - 1., bar + 1., ed + step(bar, .5) * 9.);
  o = vec4(col + (h(gl_FragCoord.xy + fract(T) * 91.) - .5) * .022, 1); }`;

/**
 * Plays it once. `box` holds the canvas `cv`; `ring` is where the black hole's ring lands.
 * onLand: Home starts to show. onEnd: the picture is gone. onQuiet: the sound is gone too, so the mic may open.
 * Returns null where it can't or shouldn't play (reduced motion, no WebGL2).
 */
export function playIntro({ box, cv, ring, onLand, onEnd, onQuiet }) {
if (matchMedia('(prefers-reduced-motion: reduce)').matches) return null;
// CAST as single strokes, in the same round shape as the ring. One row per stroke, 256 points each.
const letters = () => {
  const arc = (cx, cy, rx, ry, a, b) => (t) => { const x = (a + (b - a) * t) * Math.PI / 180; return [cx + rx * Math.cos(x), cy + ry * Math.sin(x)]; };
  const line = (...p) => (t) => { const n = p.length - 1, i = Math.min(n - 1, Math.floor(t * n)), f = t * n - i; return [p[i][0] + (p[i + 1][0] - p[i][0]) * f, p[i][1] + (p[i + 1][1] - p[i][1]) * f]; };
  const s1 = arc(.31, .755, .29, .245, 28, 270), s2 = arc(.31, .255, .31, .255, 90, -152);
  const gap = .4, xA = 1 - .1 + gap, xS = xA + .94 + gap, xT = xS + .62 + gap, all = xT + .8, cap = .19;
  const S = [[0, arc(.5, .5, .5, .5, 42, 318)], [xA, line([0, 0], [.47, 1], [.94, 0])], [xA, line([.165, .33], [.775, .33])], [xS, (t) => t < .5 ? s1(t * 2) : s2(t * 2 - 1)], [xT, line([0, 1], [.8, 1])], [xT, line([.4, 1], [.4, 0])]];
  const d = new Float32Array(256 * 6 * 4); S.forEach(([x, f], r) => { for (let i = 0; i < 256; i++) { const [a, b] = f(i / 255); d.set([(a + x - all / 2) * cap, (b - .5) * cap - .69, 0, 1], (r * 256 + i) * 4); } });
  const t = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, t); gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA32F, 256, 6, 0, gl.RGBA, gl.FLOAT, d); for (const k of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, k, gl.NEAREST); return { t };
};
// From sharpest to lightest: [lines of the picture, lines of the black hole itself, rays per point].
// Bending the light is nearly all the work, so slower PCs draw the hole smaller. Every frame looks at
// slightly different points and builds on the frames before it (GROW), which brings the detail back;
// the threads, the sparks and the name are always drawn sharp.
const STEPS = [[2160, 2160, 2], [2160, 2160, 1], [2160, 1440, 1], [2160, 1080, 1], [1440, 1080, 1], [1440, 810, 1], [1440, 630, 1], [1440, 480, 1], [1080, 480, 1], [1080, 380, 1], [900, 300, 1], [720, 240, 1]];
let gl, L, P, F, G, A, was = null, n = 0, lv = STEPS.length - 1, W = 0, H = 0, w = 0, h = 0;
function setup() {
  gl = cv.getContext('webgl2', { alpha: false, antialias: false, powerPreference: 'high-performance' });
  if (!gl || !(gl.getExtension('EXT_color_buffer_float') || gl.getExtension('EXT_color_buffer_half_float'))) return false;
  const mk = (v, f) => { const p = gl.createProgram(); for (const [t, s] of [[gl.VERTEX_SHADER, v], [gl.FRAGMENT_SHADER, f]]) { const x = gl.createShader(t); gl.shaderSource(x, s); gl.compileShader(x); if (!gl.getShaderParameter(x, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(x)); gl.attachShader(p, x); } gl.linkProgram(p); if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p)); const u = {}; for (let i = 0; i < gl.getProgramParameter(p, gl.ACTIVE_UNIFORMS); i++) { const a = gl.getActiveUniform(p, i); u[a.name] = [gl.getUniformLocation(p, a.name), a.type]; } return { p, u }; };
  P = { hole: mk(FULL, HOLE), thread: mk(THREAD, THREADF), spark: mk(SPARK, SPARKF), down: mk(FULL, DOWN), up: mk(FULL, UP), grow: mk(FULL, GROW), final: mk(FULL, FINAL) };
  gl.bindVertexArray(gl.createVertexArray()); L = letters(); return true;
}
function size() {
  const d = Math.min(devicePixelRatio || 1, 4); W = Math.round(innerWidth * d); H = Math.round(innerHeight * d); cv.width = W; cv.height = H;
  const s = Math.min(1, STEPS[lv][0] / H); w = Math.round(W * s); h = Math.round(H * s);
  for (const f of [...(F ?? []), ...(A ?? []), G]) if (f) { gl.deleteTexture(f.t); gl.deleteFramebuffer(f.f); }
  const target = (a, b) => { const t = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, t); gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA16F, a, b); for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]]) gl.texParameteri(gl.TEXTURE_2D, k, v); const f = gl.createFramebuffer(); gl.bindFramebuffer(gl.FRAMEBUFFER, f); gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t, 0); return { t, f, a, b }; };
  F = Array.from({ length: 7 }, (_, i) => target(Math.max(1, w >> i), Math.max(1, h >> i)));
  const z = Math.min(1, STEPS[lv][1] / h); G = target(Math.round(w * z), Math.round(h * z)); A = [target(w, h), target(w, h)]; was = null;
}
function run(prog, to, u, draw) {
  gl.useProgram(prog.p); gl.bindFramebuffer(gl.FRAMEBUFFER, to ? to.f : null); gl.viewport(0, 0, to ? to.a : W, to ? to.b : H);
  let unit = 0; for (const [n, [loc, type]] of Object.entries(prog.u)) { const v = u[n]; if (type === gl.SAMPLER_2D) { gl.activeTexture(gl.TEXTURE0 + unit); gl.bindTexture(gl.TEXTURE_2D, v.t); gl.uniform1i(loc, unit++); } else if (type === gl.FLOAT_VEC2) gl.uniform2f(loc, v[0], v[1]); else gl.uniform1f(loc, v); }
  draw ? draw() : gl.drawArrays(gl.TRIANGLES, 0, 3);
}
const ss = (a, b, x) => { x = Math.min(1, Math.max(0, (x - a) / (b - a))); return x * x * (3 - 2 * x); };
const mix = (a, b, x) => a + (b - a) * x;
function frame(t) {
  const tb = t - BOOM, on = tb >= 0, land = ss(TURN, LAND, t), k = ss(PULL - .3, GAP, t);
  const hit = on ? Math.exp(-tb * 6) : 0; // the boom, once
  let note = 0; for (const [x] of NOTES) if (t >= x) note += Math.exp(-(t - x) * 3.2);
  // where the ring has to end up: exactly on the Live button's ring
  const r = ring.getBoundingClientRect(), s = h / innerHeight;
  const shake = on ? .016 * hit * h : 0;
  const C = [mix(w / 2, (r.left + r.width / 2) * s, land) + shake * Math.sin(t * 71), mix(h * (on ? .53 + .05 * ss(BOOM + .3, NAME + 1, t) : .53), h - (r.top + r.height / 2) * s, land) + shake * Math.cos(t * 83)];
  const S0 = h / 2, base = S0 * 1.12;
  let S = on ? base * (1 - Math.exp(-tb * 7)) * (1 - .1 * ss(BOOM + .3, NAME + 1, t) + .012 * tb) : base * .62 * ss(PULL, GAP - .2, t) * (1 - ss(GAP - .16, GAP + .06, t));
  S = Math.exp(mix(Math.log(Math.max(S, .01)), Math.log(r.width / 2 * s / .485), land));
  const u = { C, S, hole: S / S0 * .42, S0_: S0, T: t, R: [w, h], k, L, AA: STEPS[lv][2], name: -1, gone: ss(TURN - .35, TURN + .95, t), tb: on ? tb : -1, amp: ss(0, 2.2, t) * (.6 + .35 * note), W: Math.max(1.3, h / 520),
    el: mix(on ? .085 + .016 * tb : .3, 1.54, land), az: t * .07, roll: mix(on ? -.1 + .008 * tb : -.12, 0, land), rOut: mix(on ? 3.2 + 7.2 * (1 - Math.exp(-tb * 2.2)) : 5, 3.25, ss(TURN + .5, LAND, t)),
    lum: on ? 1 + 1.5 * Math.exp(-tb * 3) : .3 * k, jet: on ? 1.1 * Math.exp(-tb * 1.6) : 0, white: ss(TURN + 1.2, LAND, t), dotL: t > GAP - .1 && !on ? .5 + .5 * Math.sin(t * 60) ** 2 : 0, fade: t > GAP && !on ? .15 : ss(0, 1.5, t) * (1 - .6 * land),
    flash: on ? 1.2 * Math.exp(-tb * 7.5) : 0, wave: on ? tb * 1.7 : 9, wAmp: on ? .2 * Math.exp(-tb * 1.9) : 0, ca: on ? .0014 + .014 * hit : .0014, bl: mix(on ? .3 : .5, .22, land) };
  gl.disable(gl.BLEND);
  const zg = G.a / w, halton = (i, b) => { let f = 1, x = 0; for (; i; i = Math.floor(i / b)) { f /= b; x += f * (i % b); } return x - .5; };
  n = n % 16 + 1; const J = [halton(n, 2), halton(n, 3)];
  run(P.hole, G, { ...u, J, C: [C[0] * zg, C[1] * zg], S: S * zg, S0_: S0 * zg });
  // How much of the last frames stays: a lot while the hole only turns, little while it changes shape.
  const calm = was && t > was.t && t - was.t < .1 && S > 4 && was.S > 4, quick = on ? Math.max(.6 * Math.exp(-tb * 3), t > TURN && t < LAND + .1 ? .3 : 0) : .25;
  run(P.grow, A[0], { X: G, Y: A[1], C, C0: was?.C ?? C, R: [w, h], J, st: [1 / G.a, 1 / G.b], S, S1: was?.S ?? S, keep: calm ? 1 - Math.max(.09, quick) : 0 });
  gl.bindFramebuffer(gl.READ_FRAMEBUFFER, A[0].f); gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, F[0].f); gl.blitFramebuffer(0, 0, w, h, 0, 0, w, h, gl.COLOR_BUFFER_BIT, gl.NEAREST);
  A.reverse(); was = { C, S, t };
  gl.enable(gl.BLEND); gl.blendFunc(gl.ONE, gl.ONE);
  if (t < GAP + .02 || (on && tb < 3.4)) run(P.thread, F[0], u, () => gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 440, 120));
  if (t > NAME && t < TURN + 1) run(P.thread, F[0], { ...u, name: t - NAME, W: Math.max(1.1, h / 760) }, () => gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 440, 96));
  if (on && tb < 4.5) run(P.spark, F[0], u, () => gl.drawArrays(gl.POINTS, 0, 1100));
  gl.disable(gl.BLEND); for (let i = 1; i < 7; i++) run(P.down, F[i], { knee: i === 1 ? .9 : 1e-5, X: F[i - 1], px: [1 / F[i].a, 1 / F[i].b] });
  gl.enable(gl.BLEND); for (let i = 5; i > 0; i--) run(P.up, F[i], { X: F[i + 1], px: [1 / F[i].a, 1 / F[i].b], st: [1 / F[i + 1].a, 1 / F[i + 1].b] });
  gl.disable(gl.BLEND); const z = H / h; run(P.final, null, { ...u, X: F[0], B: F[1], Z: F[5], st: on ? (.01 + .06 * hit) * (1 - land) : .008, bar: Math.min(.1 * H, Math.max(0, (H - W / 2.1) / 2)) * (1 - ss(TURN + .4, LAND, t)), R: [W, H], C: [C[0] * z, C[1] * z], S0_: H / 2, bl: u.bl / 3 });
  // Home appears around the ring
  const a = ss(LAND, END, t); cv.style.opacity = 1 - a; box.style.background = a > 0 ? 'transparent' : '';
}

// ---------------- running it ----------------
let ctx, vol, raf, started, ended = false, landed = false, quieting = null;
/** Fades the sound out and closes it. */
function quiet(fade = .06) {
  return (quieting ??= new Promise((done) => {
    vol?.gain.cancelScheduledValues(0); vol?.gain.setTargetAtTime(0, ctx.currentTime, fade);
    setTimeout(() => { ctx?.close().catch(() => {}); Promise.resolve(onQuiet()).then(done); }, fade * 6000);
  }));
}
function finish() {
  if (ended) return;
  ended = true; cancelAnimationFrame(raf); removeEventListener('keydown', esc); removeEventListener('resize', size); cv.removeEventListener('webglcontextlost', skip);
  gl?.getExtension('WEBGL_lose_context')?.loseContext(); // frees the graphics memory now, not whenever
  onEnd();
}
function skip() { quiet(); finish(); }
const esc = (e) => { if (e.key === 'Escape') skip(); };
try {
  if (!setup()) return null;
  // Behind the black: time the heaviest moments, from the lightest picture up, and keep the sharpest one
  // that this graphics card draws with time to spare.
  const px = new Uint8Array(4), cost = (t) => { const a = performance.now(); frame(t); gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, px); return performance.now() - a; };
  size(); for (const t of [1, BOOM + .1, NAME + 2, TURN + 1]) cost(t); // compiles, and wakes the card up
  const fits = () => { cost(BOOM + .3); return [BOOM + .3, NAME + 1.5].every((t) => Math.min(cost(t), cost(t), cost(t)) < 11); };
  if (cost(BOOM + .3) > 28 && cost(BOOM + .3) > 28) throw new Error('no usable graphics card'); // better no opening than a slide show
  while (lv > 0) { lv--; size(); if (!fits()) { lv++; size(); break; } }
  frame(0);
  ctx = new AudioContext(); vol = score(ctx, ctx.currentTime + .15);
} catch (e) {
  console.warn('opening:', e);
  ctx?.close();
  return null;
}
addEventListener('keydown', esc); addEventListener('resize', size); cv.addEventListener('webglcontextlost', skip);
started = performance.now() + 150; let last = started, slow = 0, bad = 0, drawn = 0;
const tick = (now) => {
  const t = Math.max(0, (now - started) / 1000), dt = now - last; last = now;
  slow = t > .5 && dt > 24 ? slow + 1 : Math.max(0, slow - .5); if (slow > 6 && lv < STEPS.length - 1) { lv++; slow = 0; size(); }
  bad = lv === STEPS.length - 1 && dt > 45 ? bad + 1 : Math.max(0, bad - .5); if (bad > 12) return skip(); // a slide show even at its simplest: go to Home
  if (t >= LAND && !landed) { landed = true; onLand(); }
  if (t >= END) { try { localStorage.setItem('cast.opening', `Last time: ${w} × ${h}, hole ${G.b} lines, ${STEPS[lv][2]} rays, ${Math.round(drawn / t)} pictures a second`); } catch { /* only a note */ } finish(); setTimeout(() => quiet(.12), 1800); return; } // the last chord rings out over Home
  frame(t); drawn++; raf = requestAnimationFrame(tick);
};
raf = requestAnimationFrame(tick);
return { skip, quiet, mute: (m) => quieting || vol.gain.setTargetAtTime(m ? 0 : .72, ctx.currentTime, .03) };
}
