---
id: VC-03
title: ONNX export (both models) + golden parity fixtures
status: todo
milestone: M0
model: claude-opus-5-5
effort: high
depends-on: [VC-02]
branch: agent/vc-03-onnx-export-golden
---

## Goal
ONNX audio/text encoders for both candidate models, plus golden reference outputs the Rust side must match.

## Scope
- `tools/fetch_xenova.py`: download `Xenova/clap-htsat-unfused` (`onnx/audio_model.onnx`, `onnx/text_model.onnx`,
  `tokenizer.json`, `preprocessor_config.json`) to a local dir outside git; record revision + SHA-256 + size.
- `tools/export_onnx.py`: export `laion/larger_clap_music` audio and text encoders (projected 512-dim outputs) to ONNX with
  the same input/output signatures as the Xenova files. Document opset and dynamic axes (batch of audio windows).
- `tools/golden.py`: for every fixture and both models, using the **PyTorch HF reference** (`ClapProcessor` + `ClapModel`):
  decode to 48 kHz mono, apply PLAN section 4 windowing, save mel input features, audio embeddings, and text embeddings +
  token ids for ~10 fixed queries (raw and templated). Save under `fixtures/golden/<model>/` as `.npy` + JSON index
  (keep < 20 MB; store mels for a subset if needed).
- Verify ONNX vs PyTorch embeddings (cosine >= 0.9999) for both models; confirm Xenova export matches `laion/clap-htsat-unfused`.
- Write `tools/FEATURES.md`: the exact feature-extractor behaviour for our windows (truncation/padding mode, STFT/mel params,
  normalisation, resampler used). This is the spec VC-04 implements.

## Acceptance
- Golden files committed; ONNX files NOT committed (gitignored) but reproducible from the scripts.
- Final report includes a table of ONNX-vs-PyTorch cosine per model.

## Log
- 2026-12-16 created.
- 2026-12-16 coordinator: from VC-02 review — also write the decoded 48 kHz mono samples per fixture (.npy) to fixtures/golden so VC-04 can test mel parity separately from decoding. Note fixtures: orchestra_75s mp3 is deliberately over-range (>1.0), M4A has end moov, ambient_pad_20s FLAC is the lossless >15 s clip.
- 2026-12-16 coordinator: owner chose `laion/larger_clap_general` to replace the broken `larger_clap_music` (PLAN §3 updated). Fix round: export + goldens for larger_clap_general, confirm its licence and no-fusion/512-dim config.
- 2026-12-16 coordinator (VC-06 review windowing ruling, PLAN §4): fix round 2 — update FEATURES.md §2 and golden.py: ≤15 s whole clip (head-crop 10–15 s stays, done in model input fitting); >15 s full windows on the 10 s grid + one end-aligned full window if remainder ≥ 5 s, else drop; cap 24 at floor((n−W)·i/23). Regenerate (orchestra_75s gains an exact window at 65 s; synthetic tail_5s becomes a short-whole-clip repeatpad case).
