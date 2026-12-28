# Cast

[![Release](https://img.shields.io/github/v/release/Epochiya/Cast?color=7c3aed)](https://github.com/Epochiya/Cast/releases/latest)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache--2.0-7c3aed)](LICENSE)

A lightweight, local mic enhancer for Windows.

![Cast's Home screen: the Podcast style is live, with readings for mic, voice, noise and delay](docs/images/home.png)

```
real mic -> Cast (AI noise removal + voice processing) -> virtual mic -> Discord / OBS / games
```

Sound like a podcast mic from any mic, with one scan and no knob-twiddling. Runs on your PC: no account, and Cast
sends us no data.

## Get it

1. Download `Cast-…-setup.exe` from the [latest release](https://github.com/Epochiya/Cast/releases/latest). Windows
   10 or 11, 64-bit; Cast needs no admin rights (VB-CABLE's setup does).
2. Cast isn't code-signed yet, so Windows warns you: choose **More info > Run anyway**. You can check the file
   against `SHA256SUMS.txt` first.
3. Open Cast. If you don't have VB-CABLE, Cast offers to install it; restart your PC afterwards.
4. Turn Cast on, and pick **CABLE Output** as the microphone in Discord, OBS or your game.

The [user guide](docs/USER_GUIDE.md) explains the rest.

## What it does

- **Home:** a wheel of styles (ready-made ones and your own), live readings of
  your mic, voice, room noise and delay, and a noise removal slider.
- **Your apps:** give any app its own style, and Cast switches by itself while that app listens.
- **Scan:** listens to you for half a minute, grades your mic, noise, tone, room and level, then asks how
  you want to sound and lets you hear yourself in a few styles before you save one.
- **Chain:** every processing step in plain words, for those who want to fine-tune.
- **Updates:** Cast tells you when there is a new version and installs it in one click, only if it is signed by us.
- **In the tray:** global hotkeys for mute, on/off and next style, push to talk, and start with Windows.

Other apps hear Cast through [VB-CABLE](https://vb-cable.com), free donationware by VB-Audio. Cast doesn't
include it, but offers to install it from VB-Audio's site ([details](docs/VBCABLE.md)). Cast's own virtual
mic driver comes later ([research](docs/DRIVER.md)).

| Mic Scan | Chain |
|---|---|
| ![A scan result: grade B, a good mic in an echoey room, with tips](docs/images/scan.png) | ![The chain: every step with its switch, and tone columns](docs/images/chain.png) |
| **Your apps** | **The opening** |
| ![Picking an open app to give it its own style](docs/images/your-apps.png) | ![The opening: a violet black hole above the word Cast](docs/images/opening.png) |

Screenshots use sample data.

## Noise engines

| In the app | `--engine` | Model | Model delay | CPU (one core, dev PC) |
|---|---|---|---|---|
| Balanced (default) | `dfn3` | DeepFilterNet3 | 30 ms | ~8% |
| Quick | `dfn3-ll` | DeepFilterNet3, no lookahead | 10 ms | ~30% |
| Thorough | `dpdfnet2` | DPDFNet-2 | 50 ms | most of a core |
| Lightest | `rnnoise` | RNNoise (nnnoiseless) | 10 ms | ~1% |
| None | `off` | none | 0 ms | none |

Mic-to-output delay = mic device ~10 + buffer 20 + model + chain 1.4 + output device ~10 ms: about 51 ms
with `rnnoise` and 71 ms with `dfn3`.

If the AI hasn't finished a block when it is due, that block goes out raw, so your voice keeps going. If
that keeps happening, Cast switches to RNNoise.

## Command line

`cast.exe` sits next to the app and does the same work in a terminal:

```powershell
.\cast.exe doctor                          # checks VB-CABLE, mic, models and CPU, with a fix for each problem
.\cast.exe list                            # audio devices
.\cast.exe run --input "Microphone"        # part of your mic's name; Enter stops it
.\cast.exe run --engine rnnoise --seconds 30
.\cast.exe scan                            # Mic Scan
```

Without VB-CABLE you can listen with `--output "Headphones"` (not speakers: feedback). If a device says
`[no 48 kHz]`, set it to 48000 Hz in Windows Sound settings > device Properties > Advanced.

For testing, on recordings instead of live:

```powershell
.\cast.exe capture mic.wav --seconds 30                 # raw mic to WAV
.\cast.exe render mic.wav out.wav --preset podcast      # same processing as live
.\cast.exe bench mic.wav --csv results.csv              # compare engines: DNSMOS, delay, CPU
.\cast.exe bench noisy\ --clean clean\                  # adds SI-SDR against clean originals
```

## Build it

You need Rust, Node 22 and the Visual Studio C++ build tools. From the repo folder:

```powershell
.\models\fetch.ps1
cd ui
npm ci
npm run build
npx tauri icon ../crates/cast-app/icons/source.png -o ../crates/cast-app/icons
cd ..
cargo build --release -p cast-cli -p cast-app
```

This makes `cast.exe` and `cast-app.exe` in `target\release`. Both look for the `models` folder next to
them, so copy it there. GitHub Actions builds the same way; see [docs/RELEASING.md](docs/RELEASING.md) for
the installer and releases.

## Layout

- `crates/cast-engine`: the real-time engine (WASAPI audio, AI models, processing chain, Mic Scan)
- `crates/cast-cli`: `cast.exe`
- `crates/cast-app`: the desktop app (Tauri)
- `ui`: its screens (Svelte)
- `docs`: [user guide](docs/USER_GUIDE.md), [VB-CABLE](docs/VBCABLE.md), [releasing](docs/RELEASING.md),
  [signing](docs/SIGNING.md), [driver research](docs/DRIVER.md), [full plan](docs/SPEC.md)

## Help and contributing

Found a bug or have an idea? [Open an issue](https://github.com/Epochiya/Cast/issues). See
[CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md) and the [changelog](CHANGELOG.md).

## Credits

Cast uses DeepFilterNet, DPDFNet, RNNoise and Hush for noise removal, and VB-CABLE by VB-Audio as its virtual
mic. Everyone is listed in [CREDITS.md](CREDITS.md).

## License, terms and privacy

Cast is open source under the [Apache License 2.0](LICENSE). Using the app is covered by the
[Terms of Use](TERMS.md) and the [Privacy Policy](PRIVACY.md).

Most of the code was written by an AI tool, [Claude Code](https://claude.com/claude-code), under the direction of
Cast's author. Cast isn't connected with Google Cast or with the Cast podcast studio (tryca.st).
