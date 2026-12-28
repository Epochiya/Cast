# Cast — full build spec v2

Cast is a lightweight, open-source mic enhancer for Windows. (Linux was dropped on 2026-12-08: not needed.)
Real mic -> Cast engine (AI + DSP) -> virtual mic "Cast Mic" that Discord/OBS/games use.
Goal: sound like a podcast mic from any mic, with one scan and zero knob-twiddling.

## 1. Stack
- Language: Rust for everything audio. Rust is required: real-time audio cannot tolerate GC pauses.
- UI: Tauri 2 + Svelte 5 (TypeScript). Single process. Closing the window destroys the webview
  (frees RAM); the engine keeps running in the tray.
- Audio I/O: cpal (WASAPI).
- AI inference: `tract` for DeepFilterNet (official Rust runtime); `ort` (ONNX Runtime) for other models,
  CPU by default, optional DirectML GPU.
- Loudness: `ebur128`. Lock-free plumbing: `rtrb` ring buffers, atomics / triple buffer for params.
- Virtual mic:
  - Windows: bundle the open-source Virtual Audio Driver (github.com/VirtualDrivers/Virtual-Audio-Driver) for v1.
    Investigate signing early; it may need test-signing. Fallback: VB-CABLE.

## 2. Engine architecture (the part that makes it fast)
- Fixed internal format: 48 kHz, mono, f32, 10 ms blocks (480 samples), matching the AI models.
- Threads:
  1. Audio thread (highest priority, MMCSS "Pro Audio" on Windows): zero allocations, zero locks, zero logging.
  2. AI thread: runs the model on blocks pulled from a ring buffer, pushes results back.
  3. Control thread: receives UI changes, publishes new params atomically.
  4. Meter thread: sends levels/spectrum to the UI at 60 Hz max (never per-sample).
- Param changes are smoothed (no zipper noise); preset switches crossfade over 20 ms.
- Watchdog: if the AI thread misses a deadline 3 times, auto-fall back to RNNoise; if the engine stalls,
  pass raw mic audio through so the user is never silent.
- Smart idle: when the voice activity detector says silence for a while, skip heavy model work but keep outputting clean silence.
- Offline render harness (CLI): run any preset/model on WAV files, report LUFS, latency, CPU, and DNSMOS
  quality scores, so models can be compared objectively.

## 3. AI models (swappable "Engine" setting)
- Ultra-low latency: RNNoise (nnnoiseless), ~10 ms.
- Low latency: DeepFilterNet3, no-lookahead model, ~20 ms. Measured ~4x the CPU of standard DFN3
  (~32% vs ~8% of a core on the dev PC), so it is not the default.
- Default: DeepFilterNet3 with lookahead (~40 ms): best quality per CPU (decided 2026-12-08).
- Candidate: Inworld Voice Isolator (Apache 2.0, 48 kHz). Benchmark against DFN3 with the harness;
  ship the winner as default.
- Candidate: DPDFNet (check license first).
- Optional "Other voices" mode: Hush (background-speaker suppression; 16 kHz, so only enable when the user wants it, then run bandwidth extension after it).
  Built in step 6 from [pulp-vision/Hush](https://github.com/pulp-vision/Hush) (Apache-2.0; the
  Hugging Face page `Aliados/hush` is not public). It runs on 0-8 kHz; the band above follows its
  gain, so the voice stays full band. Adds 13 ms (10 ms model + 3 ms resampling).
- Bandwidth extension: BBWEXNet (16 kHz -> 48 kHz). Auto-enabled when the scan detects a band-limited mic
  (headset/Bluetooth/laptop). Blocked (2026-12-09): the BBWEXNet repo is a demo page only, with no
  weights and no license; needs another model.

## 4. Mic Scan (the "Podcast Clear" magic)
Steps (~30 s): 8 s silence -> 15–20 s reading an on-screen script -> results.
Detects:
- noise floor + noise type (steady fan/AC vs. bursts like keyboard)
- mains hum 50/60 Hz + harmonics
- mic bandwidth (does audio stop at ~8 kHz? -> band-limited mic -> enable bandwidth extension)
- mic type guess: USB condenser / dynamic / headset / laptop array / Bluetooth
- distance from mic (proximity effect + direct-to-reverb ratio)
- room echo level
- tonal balance vs. podcast reference curve (boomy / thin / boxy / harsh / dull)
- sibilance, plosives, clipping, input level
- Windows "audio enhancements" on the real mic (warn: they fight Cast)
Results screen:
- one grade per area (Noise, Room, Tone, Level, Mic) plus an overall score
- "What Cast did" list in plain words
- physical tips when software can't fix it ("Move 10 cm closer", "Turn input gain down", "Hum detected — check the cable")
- A/B toggle: plays your scan clip raw vs. processed
- Save as preset

## 5. Processing chain (each stage auto-set by the scan)
1. Input gain staging (target speech peaks ~ -12 dBFS)
2. High-pass 60–100 Hz (from rumble) + hum notches (only if hum found). Runs *after* the AI:
   measured with `cast bench`, filtering before DeepFilterNet cost 0.19 DNSMOS OVRL (2026-12-09).
   Off by default (only when the scan finds rumble): even after the AI it cost ~0.11 OVRL.
3. AI denoise (chosen engine), strength from noise floor
4. Optional: other-voice suppression
5. Optional: bandwidth extension
6. De-reverb (only if room is echoey)
7. Soft expander (threshold just above post-AI noise floor; never choppy)
8. Plosive tamer (fast low-band dynamic cut)
9. Corrective EQ to podcast target curve (max ±6 dB per band)
10. De-esser (threshold from scan)
11. Compressor ~3:1 + "Warmth" low shelf + "Presence" 3–5 kHz
12. Breath control (attenuate breaths by a set amount, not delete)
13. Speech-only AGC (only rides level while talking)
14. True-peak limiter at -1 dBTP; live target ~ -16 LUFS short-term
Macro slider "Intensity": Subtle / Balanced / Broadcast scales stages 3–13 together.

## 6. Extra features
- Auto-adapt: background monitor of noise floor; if the room changes a lot, prompt "Environment changed — quick re-tune?" (5 s silence-only rescan).
- Per-app presets: auto-switch preset when Discord / OBS / a game is the app using Cast Mic (if detectable).
- Hotkeys: global mute, push-to-talk, cycle preset, toggle Cast on/off.
- Mute overlay: small always-on-top indicator when muted (optional).
- Monitor: hear yourself processed (headphones warning), adjustable sidetone level.
- Mini mode: floating pill with live meter, mute, preset name.
- Tray menu: on/off, preset list, mute, open, quit. Tray icon changes when muted/off.
- Presets: Podcast Clear (scanned), Gaming Chat, Natural, Streamer, Meeting; user presets export/import as JSON.
- Profiles per mic: Cast remembers a scan per physical mic and switches when you change mic.

## 7. UI / design
Look:
- Dark graphite background (#0E0F12), one accent color (pick one, e.g. teal #2DD4BF), white/grey text.
- Font: Inter (UI) + a mono font for numbers. Big, confident numbers.
- No gradients-everywhere, no emoji. Subtle depth (1px borders, soft shadows), 12–16 px radii.
- Motion: short (150–200 ms), ease-out, never blocks input. Respect reduced-motion.
Screens:
1. Home: big ON/OFF button, live split waveform (top = raw, bottom = Cast), input/output meters,
   active preset chip, Intensity slider, badges: latency (ms), CPU %, engine name. "Scan my mic" button.
2. Scan: full-window guided flow, progress ring, live waveform, script text in large type.
3. Results: grade cards, what-Cast-did list, tips, A/B toggle, Save.
4. Chain: vertical list of stages, each with on/off, one-line description, main knob; "Advanced" reveals all knobs.
5. Settings: devices, engine choice, CPU/GPU, latency mode, hotkeys, startup, updates.
Speed rules:
- Meters/waveforms drawn on <canvas> with requestAnimationFrame; data arrives max 60 Hz.
- UI never waits on the engine; all commands are fire-and-forget with state echoed back.
- Cold start to visible window < 1 s; engine alone (window closed) should be tiny in RAM.
- Every screen fully keyboard-navigable.

## 8. Privacy / rules
- 100% local. No account, no telemetry, no network except the update check (GitHub Releases, can be
  turned off), and updates and VB-CABLE when you ask for them.
- Open source. Models bundled or downloaded once from their official sources with license notes in About.

## 9. Build order
1. Passthrough: real mic -> engine -> virtual mic, with meters (prove latency + stability first).
2. RNNoise + DeepFilterNet engines + watchdog/fallback.
3. Full DSP chain with manual knobs.
4. Offline render harness + model benchmark (pick default engine).
5. Mic Scan + auto-preset + results screen.
6. Bandwidth extension + other-voice mode.
7. Tray, hotkeys, mini mode, per-mic profiles, per-app presets.
8. Polish, installer (bundles driver), updater.

Scope (2026-12-08): live mic processing only. No recorder / Studio tab / Studio Polish
(Resemble Enhance), and no Linux. The offline render harness (step 4) stays: it is a test tool
for comparing models and presets on WAV files, not a user feature.
