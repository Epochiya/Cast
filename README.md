# Cast

A lightweight, local mic enhancer for Windows (Linux later).

```
real mic -> Cast engine (AI + DSP) -> virtual mic "Cast Mic" -> Discord / OBS / games
```

Goal: sound like a podcast mic from any mic, with one scan and no knob-twiddling. 100% local, no account, no telemetry.
The full plan is in [docs/SPEC.md](docs/SPEC.md).

## Status: build step 2 — AI noise removal

The engine takes the mic, cuts it into 10 ms blocks at 48 kHz mono, removes noise on its own AI thread
and writes the result to a virtual audio cable, with meters and latency/dropout counters. No DSP chain yet.

| `--engine` | Model | Delay | CPU (share of one core, measured on the dev PC) |
|---|---|---|---|
| `off` | none | 0 ms | — |
| `rnnoise` | RNNoise (nnnoiseless) | ~10 ms | ~1% |
| `dfn3-ll` | DeepFilterNet3, no lookahead | ~20 ms | ~30% |
| `dfn3` (default) | DeepFilterNet3 | ~40 ms | ~8% |

`dfn3` is the default: the better model at a quarter of the CPU. The ~20 ms it adds over `dfn3-ll`
is not noticeable in calls or on stream.

Measured mic-to-output delay on the dev PC (20 ms buffer, 0 dropouts): `off` 40 ms, `rnnoise` 51 ms,
`dfn3-ll` 60 ms, `dfn3` 80 ms (mic device ~10 + queue 20 + model + output device ~10).
Model delays are the published figures, not yet measured; the step 4 harness will measure them.

Watchdog: a block the AI hasn't finished 30 ms after capture goes out raw, so you are never silent;
after 3 late blocks in a row Cast switches to RNNoise.

## Try it

1. Install [VB-CABLE](https://vb-audio.com/Cable/) and reboot. (Cast's own virtual mic driver comes later.)
2. Download `cast.exe` from the latest successful [build run](../../actions/workflows/build.yml) (artifact `cast-windows-x64`) and unzip it into `dist\`.
3. In a terminal:

```powershell
.\dist\cast.exe list
.\dist\cast.exe run --input "Fantech"            # Enter stops it
.\dist\cast.exe run --input "Fantech" --seconds 30
.\dist\cast.exe run --input "Fantech" --engine rnnoise
```

4. In Discord/OBS, pick **CABLE Output** as the microphone.

Without VB-CABLE you can test into headphones with `--output "Headphones"` (not speakers: feedback).
If a device says `[no 48 kHz]`, set it to 48000 Hz in Windows Sound settings > device Properties > Advanced.

## Layout

- `crates/cast-engine` — real-time engine (cpal/WASAPI, lock-free `rtrb` ring, no allocation or locks on the audio thread)
- `crates/cast-cli` — `cast list` / `cast run` with live meters

Builds run on GitHub Actions (Windows); no local Rust install needed.
