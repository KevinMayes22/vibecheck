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
