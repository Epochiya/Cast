# Models

Cast loads AI models from this folder at runtime (`cast run --models <folder>` to use another).
The model files are not stored in git; CI downloads them from their official source and ships
them next to `cast.exe`.

| File | Engine | Source | License |
|---|---|---|---|
| `DeepFilterNet3_ll_onnx.tar.gz` | `dfn3-ll` (default, ~20 ms) | [Rikorose/DeepFilterNet](https://github.com/Rikorose/DeepFilterNet/tree/7b14b895fe7fc42cab72b4a4c1e49c982bd6404b/models) @ `7b14b89` | MIT OR Apache-2.0 |
| `DeepFilterNet3_onnx.tar.gz` | `dfn3` (~40 ms) | same | MIT OR Apache-2.0 |

RNNoise (`rnnoise`) needs no file: its weights are built into the
[nnnoiseless](https://github.com/jneem/nnnoiseless) crate (BSD-3-Clause).

To fetch the files locally:

```powershell
.\models\fetch.ps1
```
