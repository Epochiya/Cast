"""Bandwidth-extension research (step 6): can AP-BWE (16 -> 48 kHz) run live in Cast?

Runs in GitHub Actions only (.github/workflows/bwe-research.yml), never in the app.

1. Builds AP-BWE (https://github.com/yxlu-0102/AP-BWE, MIT code and weights) from a pinned
   commit and checkpoint, exports it to ONNX, and checks the export against PyTorch.
2. Writes a fixed-size chunk model plus test vectors for the tract probe (tools/bwe/tract-probe).
3. Measures quality with log-spectral distance (LSD, full band and 8-24 kHz; lower is better) on
   clean VoiceBank speech band-limited to 16 kHz, for: no BWE, AP-BWE offline, AP-BWE streamed in
   10 ms chunks with shrinking look-ahead, and a DSP high-band rebuild (the fallback).
4. Measures single-thread CPU (onnxruntime) per variant.

Usage: python apbwe_eval.py --apbwe <AP-BWE checkout> --ckpt <g_16kto48k> --clean <dir of 48 kHz wavs>
       --out <dir>
"""

import argparse
import json
import os
import sys
import time
from types import SimpleNamespace

import numpy as np
import soundfile as sf
from scipy.signal import resample_poly

SR = 48_000
N_FFT, HOP, WIN = 1024, 80, 320  # AP-BWE config_16kto48k.json
BINS = N_FFT // 2 + 1
CHUNK = 6  # frames per 10 ms block (6 x 80 = 480 samples)
RF = 27  # receptive field each side, in frames: conv_pre k7 (3) + 8 ConvNeXt dwconv k7 (8 x 3)


# ---------------------------------------------------------------- STFT as AP-BWE (torch.stft, hann 320, center)
def hann(n):
    # torch.hann_window is periodic.
    return (0.5 - 0.5 * np.cos(2 * np.pi * np.arange(n) / n)).astype(np.float32)


WINDOW = np.zeros(N_FFT, np.float32)
WINDOW[(N_FFT - WIN) // 2:(N_FFT - WIN) // 2 + WIN] = hann(WIN)


def stft(x):
    pad = N_FFT // 2
    xp = np.pad(x, (pad, pad), mode="reflect")
    n = 1 + (len(xp) - N_FFT) // HOP
    idx = np.arange(N_FFT)[None, :] + HOP * np.arange(n)[:, None]
    spec = np.fft.rfft(xp[idx] * WINDOW, axis=1).T  # [BINS, T]
    log_amp = np.log(np.abs(spec) + 1e-4).astype(np.float32)
    pha = np.angle(spec).astype(np.float32)
    return log_amp, pha


def istft(log_amp, pha, length):
    spec = np.exp(log_amp) * np.exp(1j * pha)  # [BINS, T]
    frames = np.fft.irfft(spec.T, n=N_FFT, axis=1) * WINDOW
    t = frames.shape[0]
    out = np.zeros(N_FFT + HOP * (t - 1))
    norm = np.zeros_like(out)
    for i in range(t):
        out[i * HOP:i * HOP + N_FFT] += frames[i]
        norm[i * HOP:i * HOP + N_FFT] += WINDOW ** 2
    out = out / np.maximum(norm, 1e-8)
    pad = N_FFT // 2
    return out[pad:pad + length].astype(np.float32)


# ---------------------------------------------------------------- metrics
def lsd(ref, est, lo_hz=0.0):
    """Log-spectral distance (dB), STFT 2048 / 512, over bins >= lo_hz; frames with speech only."""
    n = min(len(ref), len(est))
    ref, est = ref[:n], est[:n]

    def power(x):
        w = np.hanning(2048)
        idx = np.arange(2048)[None, :] + 512 * np.arange(1 + (len(x) - 2048) // 512)[:, None]
        return np.abs(np.fft.rfft(x[idx] * w, axis=1)) ** 2 + 1e-10

    pr, pe = power(ref), power(est)
    k0 = int(round(lo_hz / (SR / 2048)))
    energy = pr.sum(axis=1)
    keep = energy > energy.max() * 1e-4  # skip silence frames
    d = 10 * np.log10(pr[keep, k0:]) - 10 * np.log10(pe[keep, k0:])
    return float(np.mean(np.sqrt(np.mean(d ** 2, axis=1))))


def band_limit(x48):
    """What a 16 kHz mic or Bluetooth link does: down to 16 kHz and back."""
    x16 = resample_poly(x48, 1, 3)
    return resample_poly(x16, 3, 1)[:len(x48)].astype(np.float32)


# ---------------------------------------------------------------- DSP fallback: high-band rebuild
def dsp_rebuild(x):
    """Spectral copy-up: fill 8-24 kHz with shifted copies of the 4-8 kHz band, shaped by a
    decaying envelope extrapolated from 5-7.5 kHz. Frame-by-frame (STFT 960/480), no look-ahead
    beyond its own window: 10 ms delay. A baseline, not tuned."""
    n_fft, hop = 960, 480
    w = np.sqrt(np.hanning(n_fft + 1)[:-1]).astype(np.float32)  # sqrt-hann: OLA to 1 at 50 %
    xp = np.pad(x, (n_fft, n_fft))
    nfr = 1 + (len(xp) - n_fft) // hop
    out = np.zeros(len(xp))
    hz = SR / n_fft
    k4, k5, k75, k8 = int(4000 / hz), int(5000 / hz), int(7500 / hz), int(8000 / hz)
    width = k8 - k4
    kbins = np.arange(n_fft // 2 + 1)
    for i in range(nfr):
        f = np.fft.rfft(xp[i * hop:i * hop + n_fft] * w)
        mag = np.abs(f)
        ref_db = 20 * np.log10(np.mean(mag[k5:k75]) + 1e-9)
        src = f[k4:k8]
        src_db = 20 * np.log10(np.abs(src) + 1e-9)
        src_flat = src / (10 ** (src_db.mean() / 20))
        new = f.copy()
        new[k8:] = 0
        k = k8
        while k < len(f):
            m = min(width, len(f) - k)
            octaves = np.log2(np.maximum(kbins[k:k + m], 1) * hz / 7000)
            target_db = ref_db - 9.0 * octaves  # -9 dB per octave above 7 kHz
            new[k:k + m] = src_flat[:m] * 10 ** (target_db / 20)
            k += m
        out[i * hop:i * hop + n_fft] += np.fft.irfft(new, n=n_fft) * w
    return out[n_fft:n_fft + len(x)].astype(np.float32)


# ---------------------------------------------------------------- AP-BWE
def load_model(apbwe_dir, ckpt):
    import torch

    sys.path.insert(0, apbwe_dir)
    from models.model import APNet_BWE_Model  # noqa: E402

    with open(os.path.join(apbwe_dir, "configs", "config_16kto48k.json")) as f:
        h = SimpleNamespace(**json.load(f))
    model = APNet_BWE_Model(h)
    state = torch.load(ckpt, map_location="cpu")
    model.load_state_dict(state["generator"])
    model.eval()

    class Wrap(torch.nn.Module):
        def __init__(self, m):
            super().__init__()
            self.m = m

        def forward(self, mag, pha):
            mag_wb, pha_wb, _ = self.m(mag, pha)
            return mag_wb, pha_wb

    return Wrap(model).eval()


def export(model, path, frames=None):
    import torch

    t = frames or 200
    mag = torch.randn(1, BINS, t)
    pha = torch.randn(1, BINS, t)
    dyn = None if frames else {"mag": {2: "T"}, "pha": {2: "T"}, "mag_wb": {2: "T"}, "pha_wb": {2: "T"}}
    torch.onnx.export(model, (mag, pha), path, input_names=["mag", "pha"], output_names=["mag_wb", "pha_wb"],
                      dynamic_axes=dyn, opset_version=14, do_constant_folding=True)


def ort_session(path):
    import onnxruntime as ort

    o = ort.SessionOptions()
    o.intra_op_num_threads = 1
    o.inter_op_num_threads = 1
    return ort.InferenceSession(path, o, providers=["CPUExecutionProvider"])


def run_offline(sess, x_lr):
    mag, pha = stft(x_lr)
    t0 = time.perf_counter()
    mw, pw = sess.run(None, {"mag": mag[None], "pha": pha[None]})
    dt = time.perf_counter() - t0
    return istft(mw[0], pw[0], len(x_lr)), dt


def run_streamed(sess, x_lr, lookahead):
    """10 ms chunks (6 frames). Each chunk sees RF frames of history and `lookahead` future frames
    (fewer than RF = the model's real look-ahead, so the edge of what has arrived is zero-padded
    inside the model). Recomputes the context every chunk, as a stateless ONNX graph must."""
    mag, pha = stft(x_lr)
    t = mag.shape[1]
    out_m = np.empty_like(mag)
    out_p = np.empty_like(pha)
    t0 = time.perf_counter()
    for s in range(0, t, CHUNK):
        a, b = max(0, s - RF), min(t, s + CHUNK + lookahead)
        mw, pw = sess.run(None, {"mag": mag[None, :, a:b], "pha": pha[None, :, a:b]})
        n = min(CHUNK, t - s)
        out_m[:, s:s + n] = mw[0][:, s - a:s - a + n]
        out_p[:, s:s + n] = pw[0][:, s - a:s - a + n]
    dt = time.perf_counter() - t0
    return istft(out_m, out_p, len(x_lr)), dt


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--apbwe", required=True)
    ap.add_argument("--ckpt", required=True)
    ap.add_argument("--clean", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--files", type=int, default=30)
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)

    import torch

    torch.set_num_threads(1)
    model = load_model(a.apbwe, a.ckpt)
    params = sum(p.numel() for p in model.parameters())

    # ONNX export (dynamic length) and check against PyTorch.
    onnx_path = os.path.join(a.out, "apbwe_16k48k.onnx")
    export(model, onnx_path)
    sess = ort_session(onnx_path)
    mag = np.random.randn(1, BINS, 300).astype(np.float32)
    pha = np.random.randn(1, BINS, 300).astype(np.float32)
    with torch.no_grad():
        tm, tp = model(torch.from_numpy(mag), torch.from_numpy(pha))
    om, op = sess.run(None, {"mag": mag, "pha": pha})
    export_err = float(max(np.abs(om - tm.numpy()).max(), np.abs(np.angle(np.exp(1j * (op - tp.numpy())))).max()))

    # Fixed-size chunk model for tract: 6 new frames + 27 history + 27 look-ahead = 60 frames.
    frames = CHUNK + 2 * RF
    chunk_path = os.path.join(a.out, "apbwe_chunk60.onnx")
    export(model, chunk_path, frames=frames)
    cm = np.random.randn(1, BINS, frames).astype(np.float32)
    cp = np.random.uniform(-np.pi, np.pi, (1, BINS, frames)).astype(np.float32)
    csess = ort_session(chunk_path)
    rm, rp = csess.run(None, {"mag": cm, "pha": cp})
    for name, arr in [("in_mag", cm), ("in_pha", cp), ("ref_mag", rm), ("ref_pha", rp)]:
        arr.astype("<f4").tofile(os.path.join(a.out, name + ".bin"))
    reps = 50
    t0 = time.perf_counter()
    for _ in range(reps):
        csess.run(None, {"mag": cm, "pha": cp})
    ort_chunk_ms = (time.perf_counter() - t0) / reps * 1000

    # Quality and CPU on band-limited clean speech.
    files = sorted(f for f in os.listdir(a.clean) if f.endswith(".wav"))[:: max(1, 824 // a.files)][: a.files]
    variants = ["no BWE", "AP-BWE offline", "AP-BWE 10 ms chunks, 27-frame look-ahead",
                "AP-BWE 10 ms chunks, 12-frame look-ahead", "AP-BWE 10 ms chunks, 6-frame look-ahead",
                "AP-BWE 10 ms chunks, no look-ahead", "DSP high-band rebuild"]
    acc = {v: {"lsd": [], "lsd_hi": [], "sec": 0.0} for v in variants}
    audio_sec = 0.0
    for f in files:
        x, sr = sf.read(os.path.join(a.clean, f), dtype="float32")
        assert sr == SR, f"{f}: {sr} Hz"
        x_lr = band_limit(x)
        audio_sec += len(x) / SR
        outs = {"no BWE": (x_lr, 0.0)}
        outs["AP-BWE offline"] = run_offline(sess, x_lr)
        for la, v in [(27, variants[2]), (12, variants[3]), (6, variants[4]), (0, variants[5])]:
            outs[v] = run_streamed(sess, x_lr, la)
        t0 = time.perf_counter()
        y = dsp_rebuild(x_lr)
        outs["DSP high-band rebuild"] = (y, time.perf_counter() - t0)
        for v, (y, dt) in outs.items():
            acc[v]["lsd"].append(lsd(x, y))
            acc[v]["lsd_hi"].append(lsd(x, y, 8000))
            acc[v]["sec"] += dt
        print(f"{f}: done", flush=True)

    delay_ms = {  # algorithmic: STFT half-window (center) + look-ahead frames + waiting for the chunk
        "no BWE": 0.0,
        "AP-BWE offline": None,
        variants[2]: (WIN / 2 + (27 + CHUNK) * HOP) / 48,
        variants[3]: (WIN / 2 + (12 + CHUNK) * HOP) / 48,
        variants[4]: (WIN / 2 + (6 + CHUNK) * HOP) / 48,
        variants[5]: (WIN / 2 + CHUNK * HOP) / 48,
        "DSP high-band rebuild": 10.0,
    }
    rows = []
    for v in variants:
        r = acc[v]
        rows.append({
            "variant": v,
            "lsd_db": round(float(np.mean(r["lsd"])), 2),
            "lsd_8k_24k_db": round(float(np.mean(r["lsd_hi"])), 2),
            "delay_ms": None if delay_ms[v] is None else round(delay_ms[v], 1),
            "cpu_rtf_1thread": round(r["sec"] / audio_sec, 3),
        })
    result = {
        "apbwe_params": params,
        "onnx_export_max_abs_err": export_err,
        "ort_chunk60_ms": round(ort_chunk_ms, 2),
        "ort_chunk60_rtf": round(ort_chunk_ms / 10.0, 3),
        "files": len(files),
        "audio_seconds": round(audio_sec, 1),
        "rows": rows,
    }
    with open(os.path.join(a.out, "results.json"), "w") as f:
        json.dump(result, f, indent=2)
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
