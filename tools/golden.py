"""Golden parity fixtures for VC-04 (Rust feature extractor + ort inference).

Usage:  python -m uv run python golden.py [--check-only]

Needs: ffmpeg on PATH; the ONNX files from fetch_xenova.py and export_onnx.py in vc_common.models_dir().
Writes fixtures/golden/ (see FEATURES.md section "Golden files"). --check-only runs every check without writing.

Reference pipeline (spec in FEATURES.md):
  ffmpeg decode (native rate, native channels, f32) -> mono mean (f64) -> polyphase Kaiser-sinc resample to 48 kHz (f64)
  -> float32 -> PLAN section 4 windows -> HF ClapProcessor (rand_trunc / repeatpad) -> ClapModel.get_audio_features.
Checks (any failure exits non-zero):
  * our numpy resampler == scipy.signal.resample_poly (max abs < 1e-6)
  * our numpy mel implementation of FEATURES.md == HF ClapFeatureExtractor (max abs < 1e-3 dB)
  * both models' processors produce byte-identical mels and token ids; tokenizers.Tokenizer(tokenizer.json) == HF ids
  * ONNX (CPU, batched) vs PyTorch cosine >= 0.9999 for audio and text, both models
  * Xenova ONNX vs laion/clap-htsat-unfused PyTorch (same as above for that model) and, if present, our own re-export
    of clap-htsat-unfused vs Xenova.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import shutil
import subprocess
import sys
from pathlib import Path

import numpy as np
import onnxruntime as ort
import scipy.signal
import tokenizers
import torch
import transformers
from transformers import ClapModel, ClapProcessor

from vc_common import (
    FIXTURES_AUDIO,
    GOLDEN_DIR,
    MAX_WINDOWS,
    MODELS,
    SAMPLE_RATE,
    SHORT_CLIP_MAX_SAMPLES,
    STRIDE_SAMPLES,
    UNDECODABLE,
    WINDOW_SAMPLES,
    models_dir,
    sha256_file,
    write_json,
)

COS_MIN = 0.9999
TEMPLATE = "This is a piece of music that sounds like: {query}"
QUERIES = [
    "Summery upbeat acoustic",
    "Rainy day in a graveyard",
    "Tense sci-fi synth pulse",
    "Cozy lo-fi coffee shop",
    "Epic orchestral boss battle",
    "calm piano at night",
    "dark ambient drone with distant thunder",
    "Café jazz à Paris — naïve “smart quotes”",
    "8-bit chiptune \U0001f3ae victory fanfare!!!",
    "HEAVY METAL guitar riff, 120 BPM",
]

# Windows whose fed samples and mel are stored (the rest only get embeddings), chosen to cover every code path
# while keeping fixtures/golden < 20 MB.  Key: window id.
STORE_MEL = {
    "ambient_pad_6s_mono_48k_24bit#0",  # 24-bit PCM, 48 kHz (no resample), repeatpad
    "guitar_solo_8s_mono_44k1_16bit#0",  # 44.1 kHz -> resampler, repeatpad with zero tail
    "ambient_pad_20s_mono_48k_16bit#0",  # lossless exact 10 s windows
    "ambient_pad_20s_mono_48k_16bit#1",
    "synth_hiphop_20s_stereo_48k#0",  # MP3 at 48 kHz: decoder only, stereo downmix
    "dark_alley_20s_stereo_44k1#0",  # Vorbis + resample + downmix
    "orchestra_20s_stereo_44k1#0",  # AAC in M4A (moov at end) + resample + downmix
    "orchestra_75s_mono_44k1#0",  # over-range MP3 (> 1.0), resample
    "synthetic:orchestra_75s_tail_5s",  # over-range, repeatpad
    "synthetic:ambient_pad_20s_head_0.7s",  # many repeats + zero tail
}


# ---------------------------------------------------------------------------------------------------------------
# Decode / mono / resample
# ---------------------------------------------------------------------------------------------------------------


def ffmpeg_version() -> str:
    out = subprocess.run(["ffmpeg", "-version"], check=True, capture_output=True, text=True).stdout
    return out.splitlines()[0]


def decode(path: Path) -> tuple[np.ndarray, int]:
    """ffmpeg decode to float32 at the native rate and channel count. Returns ([n, ch], rate). No clamping."""
    probe = subprocess.run(
        [
            "ffprobe", "-v", "error", "-select_streams", "a:0",
            "-show_entries", "stream=sample_rate,channels", "-of", "json", str(path),
        ],
        check=True, capture_output=True, text=True,
    )
    stream = json.loads(probe.stdout)["streams"][0]
    rate, channels = int(stream["sample_rate"]), int(stream["channels"])
    raw = subprocess.run(
        ["ffmpeg", "-nostdin", "-v", "error", "-i", str(path), "-map", "0:a:0", "-f", "f32le", "-c:a", "pcm_f32le", "-"],
        check=True, capture_output=True,
    ).stdout
    data = np.frombuffer(raw, dtype="<f4").reshape(-1, channels)
    return data, rate


def kaiser_sinc_filter(up: int, down: int) -> tuple[np.ndarray, int]:
    """Low-pass FIR identical to scipy.signal.resample_poly(window=('kaiser', 5.0)): returns (h * up, half_len)."""
    max_rate = max(up, down)
    f_c = 1.0 / max_rate
    half_len = 10 * max_rate
    n = 2 * half_len + 1
    m = np.arange(n, dtype=np.float64) - half_len
    h = f_c * np.sinc(f_c * m)  # np.sinc(x) = sin(pi x) / (pi x)
    h *= np.kaiser(n, 5.0)  # symmetric Kaiser, beta 5: I0(b*sqrt(1-(2k/(n-1)-1)^2)) / I0(b)
    h /= h.sum()  # unit DC gain
    return h * up, half_len


def resample_to_48k(x: np.ndarray, rate: int) -> np.ndarray:
    """Polyphase resampler (float64 in/out). y[j] = sum_i x[i] * hc[j*down - i*up], hc centred at half_len, |k| <= half_len.

    Output length ceil(n_in * up / down); samples outside x are zero (no edge padding)."""
    if rate == SAMPLE_RATE:
        return x.astype(np.float64, copy=True)
    g = math.gcd(SAMPLE_RATE, rate)
    up, down = SAMPLE_RATE // g, rate // g
    h, half_len = kaiser_sinc_filter(up, down)
    n_in = len(x)
    n_out = -(-n_in * up // down)
    j = np.arange(n_out, dtype=np.int64)
    pos = j * down  # position on the upsampled grid
    i0 = pos // up
    phase = pos - i0 * up
    y = np.zeros(n_out, dtype=np.float64)
    kmax = half_len // up + 1
    for k in range(-kmax, kmax + 1):
        i = i0 - k
        hidx = phase + k * up + half_len
        ok = (hidx >= 0) & (hidx <= 2 * half_len) & (i >= 0) & (i < n_in)
        y[ok] += x[i[ok]] * h[hidx[ok]]
    return y


def to_48k_mono(data: np.ndarray, rate: int) -> np.ndarray:
    mono = data.astype(np.float64).mean(axis=1)
    return resample_to_48k(mono, rate).astype(np.float32)


# ---------------------------------------------------------------------------------------------------------------
# Windowing (PLAN section 4) and the deterministic replacement for rand_trunc
# ---------------------------------------------------------------------------------------------------------------


def plan_windows(n: int) -> list[tuple[int, int]]:
    """(start, length) in 48 kHz samples. <= 15 s: whole clip. Else full 10 s windows on a 10 s stride (tail < 10 s
    dropped), capped at MAX_WINDOWS spread evenly (cap never reached by the fixtures)."""
    if n <= SHORT_CLIP_MAX_SAMPLES:
        return [(0, n)]
    count = (n - WINDOW_SAMPLES) // STRIDE_SAMPLES + 1
    starts = [k * STRIDE_SAMPLES for k in range(count)]
    if count > MAX_WINDOWS:
        idx = np.round(np.linspace(0, count - 1, MAX_WINDOWS)).astype(int)
        starts = [starts[i] for i in idx]
    return [(s, WINDOW_SAMPLES) for s in starts]


def extractor_input(wave: np.ndarray) -> tuple[np.ndarray, str]:
    """What we hand to the HF extractor for one PLAN window, and the extractor path it takes.

    rand_trunc would pick a random 10 s crop for 10-15 s clips; we make it deterministic by taking the head
    (offset 0) before calling the extractor, which then sees exactly 480000 samples."""
    if len(wave) > WINDOW_SAMPLES:
        return wave[:WINDOW_SAMPLES], "head_crop"
    if len(wave) == WINDOW_SAMPLES:
        return wave, "exact"
    return wave, "repeatpad"


# ---------------------------------------------------------------------------------------------------------------
# Independent numpy implementation of FEATURES.md (must equal HF)
# ---------------------------------------------------------------------------------------------------------------


def hz_to_mel_slaney(f):
    f = np.asarray(f, dtype=np.float64)
    return np.where(f >= 1000.0, 15.0 + np.log(np.maximum(f, 1e-300) / 1000.0) * (27.0 / np.log(6.4)), 3.0 * f / 200.0)


def mel_to_hz_slaney(m):
    m = np.asarray(m, dtype=np.float64)
    return np.where(m >= 15.0, 1000.0 * np.exp((np.log(6.4) / 27.0) * (m - 15.0)), 200.0 * m / 3.0)


def slaney_filterbank() -> np.ndarray:
    """[513, 64] float64."""
    fft_freqs = np.linspace(0.0, SAMPLE_RATE // 2, 513)
    mel_pts = np.linspace(hz_to_mel_slaney(50.0), hz_to_mel_slaney(14000.0), 64 + 2)
    ff = mel_to_hz_slaney(mel_pts)
    fb = np.zeros((513, 64))
    for m in range(64):
        lo, c, hi = ff[m], ff[m + 1], ff[m + 2]
        down = (fft_freqs - lo) / (c - lo)
        upw = (hi - fft_freqs) / (hi - c)
        fb[:, m] = np.maximum(0.0, np.minimum(down, upw)) * (2.0 / (hi - lo))
    return fb


_FB = slaney_filterbank()


def mel_reference(wave: np.ndarray) -> np.ndarray:
    """FEATURES.md, step by step. wave: float32, len <= 480000. Returns float32 [1001, 64]."""
    assert wave.dtype == np.float32 and 0 < len(wave) <= WINDOW_SAMPLES
    x = wave
    if len(x) < WINDOW_SAMPLES:
        x = np.tile(x, WINDOW_SAMPLES // len(x))
        x = np.concatenate([x, np.zeros(WINDOW_SAMPLES - len(x), dtype=np.float32)])
    x = np.pad(x, 512, mode="reflect").astype(np.float64)
    n = np.arange(1024)
    win = 0.5 - 0.5 * np.cos(2.0 * np.pi * n / 1024.0)  # periodic Hann
    frames = np.lib.stride_tricks.sliding_window_view(x, 1024)[::480]
    assert frames.shape[0] == 1001
    spec = np.fft.rfft(frames * win, axis=1).astype(np.complex64)  # HF stores the STFT as complex64
    power = np.abs(spec, dtype=np.float64) ** 2
    mel = np.maximum(1e-10, power @ _FB)
    return (10.0 * np.log10(np.maximum(mel, 1e-10))).astype(np.float32)


# ---------------------------------------------------------------------------------------------------------------


def cosine_rows(a: np.ndarray, b: np.ndarray) -> np.ndarray:
    a = a.astype(np.float64)
    b = b.astype(np.float64)
    return (a * b).sum(-1) / (np.linalg.norm(a, axis=-1) * np.linalg.norm(b, axis=-1))


def l2n(a: np.ndarray) -> np.ndarray:
    return (a / np.linalg.norm(a, axis=-1, keepdims=True)).astype(np.float32)


def stats(c: np.ndarray) -> dict:
    return {"min": float(c.min()), "mean": float(c.mean()), "max": float(c.max())}


class Failures:
    def __init__(self):
        self.items: list[str] = []

    def check(self, ok: bool, msg: str) -> None:
        print(("ok   " if ok else "FAIL ") + msg)
        if not ok:
            self.items.append(msg)


def onnx_session(path: Path) -> ort.InferenceSession:
    so = ort.SessionOptions()
    so.log_severity_level = 3
    return ort.InferenceSession(str(path), so, providers=["CPUExecutionProvider"])


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--check-only", action="store_true")
    args = ap.parse_args()
    torch.set_grad_enabled(False)
    fails = Failures()
    mdir = models_dir()
    onnx_dirs = {
        "clap-htsat-unfused": mdir / "xenova-clap-htsat-unfused",
        "larger_clap_music": mdir / "larger_clap_music",
    }
    for d in onnx_dirs.values():
        if not (d / "onnx" / "audio_model.onnx").exists():
            sys.exit(f"missing {d}; run fetch_xenova.py and export_onnx.py first")

    # ---- decode every fixture ----------------------------------------------------------------------------------
    fixtures = []
    waves: dict[str, np.ndarray] = {}
    for path in sorted(FIXTURES_AUDIO.iterdir()):
        if path.suffix == ".md" or path.name in UNDECODABLE:
            continue
        data, rate = decode(path)
        mono48 = to_48k_mono(data, rate)
        if rate != SAMPLE_RATE:
            ref = scipy.signal.resample_poly(data.astype(np.float64).mean(axis=1), SAMPLE_RATE, rate,
                                             window=("kaiser", 5.0))
            err = float(np.abs(ref - mono48.astype(np.float64)).max())
            fails.check(len(ref) == len(mono48) and err < 1e-6,
                        f"resampler == scipy.resample_poly for {path.name} (max abs {err:.2e})")
        stem = path.stem
        waves[stem] = mono48
        fixtures.append(
            {
                "fixture": path.name,
                "id": stem,
                "file_sha256": sha256_file(path),
                "native_rate": rate,
                "native_channels": int(data.shape[1]),
                "native_frames": int(data.shape[0]),
                "n_samples_48k": int(len(mono48)),
                "duration_s": len(mono48) / SAMPLE_RATE,
                "peak_abs": float(np.abs(mono48).max()),
                "rms": float(np.sqrt(np.mean(mono48.astype(np.float64) ** 2))),
                "sha256_48k_f32le": hashlib.sha256(mono48.astype("<f4").tobytes()).hexdigest(),
            }
        )
        print(f"decoded {path.name}: {rate} Hz x{data.shape[1]}, {data.shape[0]} frames -> {len(mono48)} @48k, "
              f"peak {fixtures[-1]['peak_abs']:.3f}")

    # ---- windows ------------------------------------------------------------------------------------------------
    windows = []
    for fx in fixtures:
        for k, (start, length) in enumerate(plan_windows(fx["n_samples_48k"])):
            windows.append({"id": f"{fx['id']}#{k}", "source": fx["id"], "start": start, "length": length,
                            "synthetic": False})
    tail_src = waves["orchestra_75s_mono_44k1"]
    windows.append({"id": "synthetic:orchestra_75s_tail_5s", "source": "orchestra_75s_mono_44k1",
                    "start": 70 * SAMPLE_RATE, "length": len(tail_src) - 70 * SAMPLE_RATE, "synthetic": True,
                    "note": "PLAN windows drop the < 10 s tail; this case exercises repeatpad on over-range audio"})
    windows.append({"id": "synthetic:ambient_pad_20s_head_12s", "source": "ambient_pad_20s_mono_48k_16bit",
                    "start": 0, "length": 12 * SAMPLE_RATE, "synthetic": True,
                    "note": "a 10-15 s whole-clip window: rand_trunc made deterministic by head crop; its mel must equal "
                            "ambient_pad_20s_mono_48k_16bit#0"})
    windows.append({"id": "synthetic:ambient_pad_20s_head_0.7s", "source": "ambient_pad_20s_mono_48k_16bit",
                    "start": 0, "length": int(0.7 * SAMPLE_RATE), "synthetic": True,
                    "note": "repeatpad: 14 repeats + 9600 zeros"})
    for w in windows:
        w["start_s"] = w["start"] / SAMPLE_RATE

    # ---- features: HF processors for both models vs our reference ------------------------------------------------
    processors = {mid: ClapProcessor.from_pretrained(repo, revision=rev) for mid, (repo, rev) in MODELS.items()}
    feats = []
    for w in windows:
        seg = waves[w["source"]][w["start"]: w["start"] + w["length"]]
        fed, mode = extractor_input(seg)
        w["extractor_path"] = mode
        w["fed_length"] = int(len(fed))
        per_model = []
        for mid, proc in processors.items():
            out = proc(audio=fed, sampling_rate=SAMPLE_RATE, return_tensors="np")
            per_model.append(out["input_features"])
        fails.check(all(np.array_equal(per_model[0], p) for p in per_model[1:]),
                    f"mel identical across models for {w['id']}")
        mel_hf = per_model[0][0, 0]
        assert mel_hf.shape == (1001, 64) and mel_hf.dtype == np.float32
        err = float(np.abs(mel_reference(fed) - mel_hf).max())
        w["mel_ref_vs_hf_max_abs_db"] = err
        fails.check(err < 1e-3, f"FEATURES.md mel == HF for {w['id']} ({mode}, max abs {err:.2e} dB)")
        feats.append(mel_hf)
    feats_arr = np.stack(feats)[:, None]  # [N, 1, 1001, 64]
    head12 = next(i for i, w in enumerate(windows) if w["id"] == "synthetic:ambient_pad_20s_head_12s")
    first = next(i for i, w in enumerate(windows) if w["id"] == "ambient_pad_20s_mono_48k_16bit#0")
    fails.check(np.array_equal(feats_arr[head12], feats_arr[first]), "head-crop 12 s mel == 20 s FLAC window 0 mel")

    # ---- tokens ---------------------------------------------------------------------------------------------------
    texts = [{"kind": "raw", "query": q, "text": q} for q in QUERIES]
    texts += [{"kind": "templated", "query": q, "text": TEMPLATE.format(query=q)} for q in QUERIES]
    for t in texts:
        ids_per_model = [proc.tokenizer(t["text"])["input_ids"] for proc in processors.values()]
        fails.check(all(i == ids_per_model[0] for i in ids_per_model), f"token ids identical across models: {t['text']!r}")
        t["input_ids"] = ids_per_model[0]
    for mid, d in onnx_dirs.items():
        tk = tokenizers.Tokenizer.from_file(str(d / "tokenizer.json"))
        ok = all(tk.encode(t["text"]).ids == t["input_ids"] for t in texts)
        fails.check(ok, f"tokenizers.Tokenizer({d.name}/tokenizer.json) ids == HF ids for all {len(texts)} texts")

    # ---- embeddings -----------------------------------------------------------------------------------------------
    results = {}
    model_meta = {}
    emb_out = {}
    for mid, (repo, rev) in MODELS.items():
        model = ClapModel.from_pretrained(repo, revision=rev).eval()
        fails.check(not model.config.audio_config.enable_fusion, f"{mid}: enable_fusion is False")
        pt_audio = np.concatenate([
            model.get_audio_features(input_features=torch.from_numpy(feats_arr[i: i + 1])).pooler_output.numpy()
            for i in range(len(feats_arr))
        ])
        pt_text = np.concatenate([
            model.get_text_features(input_ids=torch.tensor([t["input_ids"]]),
                                    attention_mask=torch.ones(1, len(t["input_ids"]), dtype=torch.long)
                                    ).pooler_output.numpy()
            for t in texts
        ])
        sa = onnx_session(onnx_dirs[mid] / "onnx" / "audio_model.onnx")
        st = onnx_session(onnx_dirs[mid] / "onnx" / "text_model.onnx")
        ox_audio = sa.run(None, {"input_features": feats_arr})[0]  # one batch of all windows
        ox_audio1 = sa.run(None, {"input_features": feats_arr[:1]})[0]  # batch of 1
        ox_text = np.concatenate([st.run(None, {"input_ids": np.array([t["input_ids"]], dtype=np.int64)})[0]
                                  for t in texts])
        ca, ct = cosine_rows(pt_audio, ox_audio), cosine_rows(pt_text, ox_text)
        cb = float(cosine_rows(ox_audio[:1], ox_audio1)[0])
        results[mid] = {"onnx": onnx_dirs[mid].name, "audio_cos": stats(ca), "text_cos": stats(ct),
                        "onnx_batch1_vs_batchN_cos": cb,
                        "onnx_raw_norm_audio": stats(np.linalg.norm(ox_audio, axis=-1))}
        fails.check(ca.min() >= COS_MIN, f"{mid}: ONNX vs PyTorch audio cos min {ca.min():.7f} mean {ca.mean():.7f}")
        fails.check(ct.min() >= COS_MIN, f"{mid}: ONNX vs PyTorch text cos min {ct.min():.7f} mean {ct.mean():.7f}")
        fails.check(cb >= 0.99999, f"{mid}: ONNX batch 1 vs batch {len(feats_arr)} cos {cb:.7f}")
        emb_out[mid] = {"audio_embeds.npy": l2n(pt_audio), "audio_embeds_onnx.npy": l2n(ox_audio),
                        "text_embeds.npy": l2n(pt_text), "text_embeds_onnx.npy": l2n(ox_text)}
        manifest = json.loads((onnx_dirs[mid] / "MANIFEST.json").read_text(encoding="utf-8"))
        model_meta[mid] = {"pytorch_repo": repo, "pytorch_revision": rev, "onnx_dir": onnx_dirs[mid].name,
                           "onnx_manifest": manifest}
        del model

    # Our own re-export of clap-htsat-unfused vs the published Xenova file (exporter sanity), if present.
    own = mdir / "clap-htsat-unfused" / "onnx" / "audio_model.onnx"
    if own.exists():
        o_a = onnx_session(own).run(None, {"input_features": feats_arr})[0]
        x_a = onnx_session(onnx_dirs["clap-htsat-unfused"] / "onnx" / "audio_model.onnx").run(
            None, {"input_features": feats_arr})[0]
        c = cosine_rows(o_a, x_a)
        results["own_export_unfused_vs_xenova_audio_cos"] = stats(c)
        fails.check(c.min() >= COS_MIN, f"own re-export of clap-htsat-unfused vs Xenova audio cos min {c.min():.7f}")

    # Sanity: text-audio retrieval is not garbage (informational).
    for mid in MODELS:
        a = emb_out[mid]["audio_embeds.npy"]
        t = emb_out[mid]["text_embeds.npy"]
        sims = t[len(QUERIES):] @ a.T
        best = [windows[int(i)]["id"] for i in sims.argmax(axis=1)]
        results[mid]["templated_query_top_window"] = dict(zip(QUERIES, best))

    print(json.dumps(results, indent=2, ensure_ascii=False))
    if fails.items:
        print(f"\n{len(fails.items)} check(s) FAILED")
        sys.exit(1)
    if args.check_only:
        print("all checks passed (--check-only: nothing written)")
        return

    # ---- write ----------------------------------------------------------------------------------------------------
    if GOLDEN_DIR.exists():
        shutil.rmtree(GOLDEN_DIR)
    (GOLDEN_DIR / "samples").mkdir(parents=True)
    (GOLDEN_DIR / "mel").mkdir()
    for i, w in enumerate(windows):
        w["index"] = i
        if w["id"] in STORE_MEL:
            fname = w["id"].replace("synthetic:", "synthetic_").replace("#", "_w") + ".npy"
            seg = waves[w["source"]][w["start"]: w["start"] + w["length"]]
            np.save(GOLDEN_DIR / "samples" / fname, seg.astype("<f4"))
            np.save(GOLDEN_DIR / "mel" / fname, feats_arr[i, 0].astype("<f4"))
            w["samples_file"] = f"samples/{fname}"
            w["mel_file"] = f"mel/{fname}"
    for mid, files in emb_out.items():
        (GOLDEN_DIR / mid).mkdir()
        for name, arr in files.items():
            np.save(GOLDEN_DIR / mid / name, arr.astype("<f4"))
    for i, t in enumerate(texts):
        t["index"] = i

    index = {
        "description": "Golden parity fixtures for VC-04. Spec: tools/FEATURES.md. Generated by tools/golden.py.",
        "generator": {
            "python": sys.version.split()[0], "torch": torch.__version__, "transformers": transformers.__version__,
            "onnxruntime": ort.__version__, "numpy": np.__version__, "tokenizers": tokenizers.__version__,
            "ffmpeg": ffmpeg_version(),
        },
        "sample_rate": SAMPLE_RATE,
        "feature_shape": [1, 1001, 64],
        "template": TEMPLATE,
        "embeddings": "rows are L2-normalised float32 [n, 512]; audio rows follow windows[].index, text rows follow "
                      "texts[].index. *_onnx.npy = onnxruntime CPU output of the model's ONNX file (normalised); "
                      "the others = PyTorch ClapModel.get_audio_features / get_text_features.",
        "models": model_meta,
        "parity": results,
        "fixtures": fixtures,
        "windows": windows,
        "texts": texts,
    }
    write_json(GOLDEN_DIR / "index.json", index)
    total = sum(p.stat().st_size for p in GOLDEN_DIR.rglob("*") if p.is_file())
    print(f"wrote {GOLDEN_DIR} ({total / 1e6:.2f} MB)")


if __name__ == "__main__":
    main()
