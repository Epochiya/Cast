# Credits

Cast stands on other people's work. Thank you to:

## Noise removal models

| Project | By | Used for | License |
|---|---|---|---|
| [DeepFilterNet](https://github.com/Rikorose/DeepFilterNet) | Hendrik Schröter and contributors | the Balanced and Quick engines | MIT or Apache-2.0 |
| [DPDFNet](https://github.com/ceva-ip/DPDFNet) | Ceva | the Thorough engine | Apache-2.0 |
| [RNNoise](https://github.com/xiph/rnnoise), through [nnnoiseless](https://github.com/jneem/nnnoiseless) | Jean-Marc Valin, Xiph.Org and contributors; nnnoiseless by Joe Neeman | the Lightest engine | BSD-3-Clause |
| [Hush](https://github.com/pulp-vision/Hush) | pulp-vision | turning other voices down | Apache-2.0 |
| [DNSMOS](https://github.com/microsoft/DNS-Challenge) | © Microsoft Corporation | the AI listener in the Mic Scan, and `cast bench` scores | CC BY 4.0 |

The files are used unmodified (some are renamed). Exact versions and links: [models/README.md](models/README.md).

## Virtual microphone

[VB-CABLE](https://vb-cable.com) by VB-Audio Software (Vincent Burel) carries Cast's sound to other apps. It is
donationware, it isn't included with Cast, and Cast isn't affiliated with VB-Audio. If you use it, consider
donating to them.

## Built with

- [Rust](https://www.rust-lang.org), [Tauri](https://tauri.app), [Svelte](https://svelte.dev) and
  [Vite](https://vite.dev)
- [tract](https://github.com/sonos/tract) by Sonos, which runs the models
- [cpal](https://github.com/RustAudio/cpal), [RustFFT](https://github.com/ejmahler/RustFFT),
  [rtrb](https://github.com/mgeier/rtrb), [hound](https://github.com/ruuda/hound),
  [ndarray](https://github.com/rust-ndarray/ndarray) and [ureq](https://github.com/algesten/ureq)
- [Bricolage Grotesque](https://github.com/ateliertriay/bricolage) by Atelier Triay, the typeface
  (SIL Open Font License 1.1)
- Shader functions in the opening by [David Hoskins](https://www.shadertoy.com/view/4djSRW) and
  [MJP](https://gist.github.com/TheRealMJP/c83b8c0f46b63f3a88a5986f4fa982b1) (MIT)

Every download contains `THIRD_PARTY_LICENSES.txt`, with the full license text of everything inside it.

Windows, Discord, OBS and other product names belong to their owners. Cast isn't affiliated with them, and
isn't connected with Google Cast or with the Cast podcast studio (tryca.st).

Most of Cast's code was written by [Claude Code](https://claude.com/claude-code), an AI tool by Anthropic, under
the direction of Cast's author. Anthropic doesn't make, sponsor or approve Cast.
