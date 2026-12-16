---
id: VC-04
title: Rust CLAP feature extractor + ort inference parity (GO/NO-GO)
status: todo
milestone: M0
model: claude-opus-5-5
effort: xhigh
depends-on: [VC-03]
branch: agent/vc-04-rust-parity
---

## Goal
Prove the Rust-native design: Rust produces the same embeddings as the Python reference.

## Scope
- `vc-core::model`:
  - Mel feature extractor per `tools/FEATURES.md` in pure Rust (`realfft`/`rustfft`).
  - Resampling to 48 kHz mono close enough to the golden pipeline for embedding parity (document the resampler; VC-06 reuses it).
  - Text: `tokenizers` with the model's `tokenizer.json`; padding/truncation identical to HF.
  - `ort` sessions for audio + text encoders; execution providers **DirectML then CPU** with automatic fallback;
    expose the active device. Batched audio inference. L2 normalisation.
- Parity tests against `fixtures/golden/` for both models: token ids exact; mel max-abs error and embedding cosine within
  tolerances you justify (target cosine >= 0.999 vs PyTorch).
- Benchmark windows/sec on DirectML and CPU on this machine.

## Acceptance
- Parity tests green on CPU; DirectML result reported (GPU tests may be `#[ignore]`).
- **If parity cannot be reached after a serious effort: set `status: blocked`, document exactly where it diverges, and stop.**
  The coordinator returns to the owner (fallback: Python sidecar).

## Log
- 2026-12-16 created.
- 2026-12-16 coordinator (VC-03 review): test decoded lengths against fixtures/golden index.json `native_frames` (symphonia `enable_gapless` for MP3, M4A edit list / AAC priming); tokenizer.json enables BatchLongest padding and the text graph has no attention_mask — use single `encode` or `with_padding(None)`, enforce 512 tokens yourself; guard the resampler against odd rates (huge filters) and zero-length input. ONNX outputs are not L2-normalised; goldens are.
- 2026-12-16 coordinator (VC-06 review): VC-04 owns fitting windows to the model input (exact / repeatpad <10 s / head-crop 10–15 s whole clip, target from preprocessor nb_max_samples). Replace vc-core audio/resample.rs with VC-03's spec'd resample_poly (Kaiser β=5, half_len=10·max(up,down), n_out=ceil) — VC-06's own resampler (β=10, 32 zc) won't match goldens; keep the single swap point.
- 2026-12-16 coordinator: VC-03 merged. Spec = tools/FEATURES.md; goldens in fixtures/golden (index.json has window_rule.cases — use them as test vectors against vc_core::audio::plan_windows, which already implements the settled rule incl. the end-aligned window counting toward the 24 cap). Models (unfused Xenova ONNX + our larger_clap_general export) are in D:\src\Vibecheck\models\ (gitignored; VC_MODELS_DIR overrides). Synthetic golden windows are at indices 19–21 (don't hard-code).
