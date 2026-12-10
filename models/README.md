# Models

Cast loads AI models from this folder at runtime (`cast run --models <folder>` to use another).
The model files are not stored in git; CI downloads them from their official source and ships
them next to `cast.exe`.

| File | Engine | Source | License |
|---|---|---|---|
| `DeepFilterNet3_onnx.tar.gz` | `dfn3` (default, 30 ms) | [Rikorose/DeepFilterNet](https://github.com/Rikorose/DeepFilterNet/tree/7b14b895fe7fc42cab72b4a4c1e49c982bd6404b/models) @ `7b14b89` | MIT OR Apache-2.0 |
| `DeepFilterNet3_ll_onnx.tar.gz` | `dfn3-ll` (10 ms, ~3-4x the CPU) | same | MIT OR Apache-2.0 |
| `hush_16k_onnx.tar.gz` | other-voices suppression (`"voices": { "enabled": true }`, +13 ms) | [pulp-vision/Hush](https://github.com/pulp-vision/Hush/tree/9f6414e91461a8f4bdf9840c0cdcdcb7da986339/deployment/models) `deployment/models/advanced_dfnet16k_model_best_onnx.tar.gz` @ `9f6414e` (a DeepFilterNet3 fine-tuned at 16 kHz to also suppress background speakers) | Apache-2.0 |
| `dpdfnet2_48khz_hr.onnx` | `dpdfnet2` (candidate) | [Ceva-IP/DPDFNet](https://huggingface.co/Ceva-IP/DPDFNet/tree/dd6818d00f50c836fed43a6243ebe49116de5964/onnx) `onnx/dpdfnet2_48khz_hr.onnx` @ `dd6818d` (code: [ceva-ip/DPDFNet](https://github.com/ceva-ip/DPDFNet)) | Apache-2.0 (code and weights) |
| `dpdfnet8_48khz_hr.onnx` | `dpdfnet8` (candidate) | same, `onnx/dpdfnet8_48khz_hr.onnx` | Apache-2.0 (code and weights) |
| `DNSMOS_sig_bak_ovr.onnx` | `cast bench` quality scores only (not used live) | [microsoft/DNS-Challenge](https://github.com/microsoft/DNS-Challenge/tree/785ab12275d5cf9341c5e946b0eee9f8825ece3b/DNSMOS/DNSMOS) `DNSMOS/DNSMOS/sig_bak_ovr.onnx` @ `785ab12` | CC BY 4.0, © Microsoft Corporation |

RNNoise (`rnnoise`) needs no file: its weights are built into the
[nnnoiseless](https://github.com/jneem/nnnoiseless) crate (BSD-3-Clause).

To fetch the files locally:

```powershell
.\models\fetch.ps1
```
