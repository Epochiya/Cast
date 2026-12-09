# Models

Cast loads AI models from this folder at runtime (`cast run --models <folder>` to use another).
The model files are not stored in git; CI downloads them from their official source and ships
them next to `cast.exe`.

| File | Engine | Source | License |
|---|---|---|---|
| `DeepFilterNet3_onnx.tar.gz` | `dfn3` (default, 30 ms) | [Rikorose/DeepFilterNet](https://github.com/Rikorose/DeepFilterNet/tree/7b14b895fe7fc42cab72b4a4c1e49c982bd6404b/models) @ `7b14b89` | MIT OR Apache-2.0 |
| `DeepFilterNet3_ll_onnx.tar.gz` | `dfn3-ll` (10 ms, ~3-4x the CPU) | same | MIT OR Apache-2.0 |
| `DNSMOS_sig_bak_ovr.onnx` | `cast bench` quality scores only (not used live) | [microsoft/DNS-Challenge](https://github.com/microsoft/DNS-Challenge/tree/785ab12275d5cf9341c5e946b0eee9f8825ece3b/DNSMOS/DNSMOS) `DNSMOS/DNSMOS/sig_bak_ovr.onnx` @ `785ab12` | CC BY 4.0, © Microsoft Corporation |

RNNoise (`rnnoise`) needs no file: its weights are built into the
[nnnoiseless](https://github.com/jneem/nnnoiseless) crate (BSD-3-Clause).

To fetch the files locally:

```powershell
.\models\fetch.ps1
```
