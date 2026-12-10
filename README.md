# Cast

A lightweight, local mic enhancer for Windows.

```
real mic -> Cast engine (AI + DSP) -> virtual mic "Cast Mic" -> Discord / OBS / games
```

Goal: sound like a podcast mic from any mic, with one scan and no knob-twiddling. 100% local, no account, no telemetry.
The full plan is in [docs/SPEC.md](docs/SPEC.md). **Using Cast:** see the [user guide](docs/USER_GUIDE.md).

## Status: build steps 1–4 done (engine, AI, DSP chain, test tools)

The engine takes the mic, cuts it into 10 ms blocks at 48 kHz mono, removes noise on its own AI thread
and writes the result to a virtual audio cable, through the full DSP chain (gain, high-pass, hum,
expander, plosives, EQ, de-esser, compressor, tone, breaths, AGC, true-peak limiter), with meters.

| `--engine` | Model | Model delay (measured) | CPU (share of one core, dev PC, live) |
|---|---|---|---|
| `off` | none | 0 ms | — |
| `rnnoise` | RNNoise (nnnoiseless) | 10 ms | ~1% |
| `dfn3-ll` | DeepFilterNet3, no lookahead | 10 ms | ~30% |
| `dfn3` (default) | DeepFilterNet3 | 30 ms | ~8% |

`dfn3` is the default: the better model at a quarter of the CPU of `dfn3-ll`, for 20 ms more delay.

Mic-to-output delay = mic device ~10 + queue 20 (`--buffer-ms`) + model + chain 1.4 + output device ~10 ms,
so about 51 ms with `rnnoise` and 71 ms with `dfn3`.

Watchdog: a block the AI hasn't finished when it is due goes out raw, so you are never silent;
after 3 late blocks in a row Cast switches to RNNoise.

## Testing tools

```powershell
.\dist\cast.exe capture mic.wav --input "Fantech" --seconds 30   # developer tool: raw mic to WAV
.\dist\cast.exe render mic.wav out.wav --preset podcast          # same pipeline as live, offline
.\dist\cast.exe bench mic.wav --csv results.csv                  # compare engines: DNSMOS, delay, CPU
.\dist\cast.exe bench noisy\ --clean clean\                      # adds SI-SDR against clean originals
```

## Try it

1. Install [VB-CABLE](https://vb-audio.com/Cable/) and reboot; see [docs/VBCABLE.md](docs/VBCABLE.md). (Cast's own virtual mic driver comes later: [docs/DRIVER.md](docs/DRIVER.md).)
2. Download `cast.exe` from the latest successful [build run](../../actions/workflows/build.yml) (artifact `cast-windows-x64`) and unzip it into `dist\`.
3. Check the setup: `cast doctor` checks VB-CABLE, 48 kHz on both cable ends, your mic, the model files and CPU headroom,
   and prints a one-line fix for anything wrong (exit code 1 if something fails).
4. In a terminal:

```powershell
.\dist\cast.exe doctor
.\dist\cast.exe list
.\dist\cast.exe run --input "Fantech"            # Enter stops it
.\dist\cast.exe run --input "Fantech" --seconds 30
.\dist\cast.exe run --input "Fantech" --engine rnnoise
```

5. In Discord/OBS, pick **CABLE Output** as the microphone ([how](docs/VBCABLE.md#pick-it-in-your-apps)).

Without VB-CABLE you can test into headphones with `--output "Headphones"` (not speakers: feedback).
If a device says `[no 48 kHz]`, set it to 48000 Hz in Windows Sound settings > device Properties > Advanced.

## Layout

- `crates/cast-engine` — real-time engine (cpal/WASAPI, lock-free `rtrb` ring, no allocation or locks on the audio thread)
- `crates/cast-cli` — `cast list` / `cast run` with live meters

Builds run on GitHub Actions (Windows); no local Rust install needed.
