# Cast

A lightweight, local mic enhancer for Windows (Linux later).

```
real mic -> Cast engine (AI + DSP) -> virtual mic "Cast Mic" -> Discord / OBS / games
```

Goal: sound like a podcast mic from any mic, with one scan and no knob-twiddling. 100% local, no account, no telemetry.
The full plan is in [docs/SPEC.md](docs/SPEC.md).

## Status: build step 1 — passthrough

The engine takes the mic, cuts it into 10 ms blocks at 48 kHz mono, runs them through a processor
(currently passthrough) and writes them to a virtual audio cable, with meters and latency/dropout counters.
No AI or DSP yet.

## Try it

1. Install [VB-CABLE](https://vb-audio.com/Cable/) and reboot. (Cast's own virtual mic driver comes later.)
2. Download `cast.exe` from the latest successful [build run](../../actions/workflows/build.yml) (artifact `cast-windows-x64`) and unzip it into `dist\`.
3. In a terminal:

```powershell
.\dist\cast.exe list
.\dist\cast.exe run --input "Fantech"            # Enter stops it
.\dist\cast.exe run --input "Fantech" --seconds 30
```

4. In Discord/OBS, pick **CABLE Output** as the microphone.

Without VB-CABLE you can test into headphones with `--output "Headphones"` (not speakers: feedback).
If a device says `[no 48 kHz]`, set it to 48000 Hz in Windows Sound settings > device Properties > Advanced.

## Layout

- `crates/cast-engine` — real-time engine (cpal/WASAPI, lock-free `rtrb` ring, no allocation or locks on the audio thread)
- `crates/cast-cli` — `cast list` / `cast run` with live meters

Builds run on GitHub Actions (Windows); no local Rust install needed.
