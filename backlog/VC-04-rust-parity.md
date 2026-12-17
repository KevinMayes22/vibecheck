---
id: VC-04
title: Rust CLAP feature extractor + ort inference parity (GO/NO-GO)
status: done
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
- 2026-12-16 builder (Opus 5.5): **GO.** Parity reached at every stage for both models, on CPU and DirectML.
  - Built `vc-core::model` (`fit.rs` exact/repeatpad/head-crop, `mel.rs` pure-Rust log-mel with realfft in float64 +
    complex64 rounding, `config.rs` refuses any `preprocessor_config.json` other than the implemented one, `text.rs`
    tokenizers 0.23.2 with padding + truncation off and a 512-token reject (`TextTooLong`, no silent truncation),
    `runtime.rs` ort 2.0.0-rc.15 / onnxruntime 1.31 with DirectML (high-performance GPU) -> CPU fallback and
    telemetry off, `encoder.rs` batched `AudioEncoder`/`TextEncoder` with L2 normalisation; equal-length text batching
    only). `audio/resample.rs` replaced by the FEATURES.md resample_poly (Kaiser beta 5, half_len 10*max, ceil
    length, same accumulation order as golden.py); API kept (`Resampler::new/output_len/process_range`, `resample`),
    plus `ResamplePath` (rates with max(up,down) > 1000 use the nearest fraction within 1000; standard rates exact).
  - Parity (tests/model_parity.rs, CPU): resampler + lossless decode **bit-exact** (0 of 1.92 M samples differ);
    lossy decode symphonia vs ffmpeg SNR 123-140 dB; mel from stored samples **bit-exact** (0 of 12 x 64064 values);
    audio 1-cos vs PyTorch max 1.6e-10 (unfused) / 1.2e-10 (larger) from golden mels and from stored samples,
    max 1.1e-7 / 3.0e-7 end to end from the fixture files (all 22 windows); text 1-cos max 2.9e-12 / 1.9e-12; token
    ids exact for all 20 texts with all three tokenizer.json files; window_rule.cases (11) match plan_windows.
    Tolerances (justified in the test file): mel 1e-4 dB, lossy SNR > 100 dB, cos >= 0.999999 for same input,
    >= 0.99999 end to end (ticket target 0.999). DirectML (tests/model_gpu.rs, ignored, run locally): same numbers.
  - Benchmark (release, RTX 5070 Laptop via DirectML / Ryzen 9 8940HX CPU; shared machine, +-20 % run to run),
    windows/s at batch 1 / 8 / 32: unfused DirectML 26-48 / 43-60 / 61-75, CPU 18-19 / 23 / 20-21; larger_clap_general
    DirectML 30-42 / 35-43 / 47-63, CPU 11 / 12 / 11. Text query: DirectML 5-8 ms, CPU 13-15 ms. Mel 4-5 ms/window
    (one thread), 75 s MP3 decode 20 ms + resample 60 ms.
  - onnxruntime: statically linked (no onnxruntime.dll); the exe imports DirectML.dll (load-time, not delay-loaded;
    1.15.4 is copied to target/<profile>/ by ort's copy-dylibs) and the MSVC C++ runtime MSVCP140.dll + MSVCP140_1.dll.
    Checked by linking the model into the Tauri exe (temporary probe, reverted): links with Tauri's static vcruntime
    and runs on DirectML. ort downloads the prebuilt binaries at build time (cdn.pyke.io, SHA-256 checked, cached in
    %LOCALAPPDATA%\ort.pyke.io) - CI needs network for that.
  - Tests: cargo test --workspace = 121 unit + 19 audio + 14 parity (all ran locally with the models present; in CI
    without models the 7 model/tokenizer tests print SKIP and pass) + 3 ignored DirectML/benchmark tests (run locally,
    pass). Gates: fmt, clippy -D warnings, test, pnpm build, pnpm test.
  - For VC-08: `TextEncoder::embed` on the templated query (`apply_template(DEFAULT_QUERY_TEMPLATE, q)`), rows are
    unit length; `TextTooLong` for > 512 tokens. For VC-09: decode threads can call `MelExtractor::features` (Send +
    Sync, ~5 ms/window) and the inference thread `AudioEncoder::embed_features` (batch 32 is best on DirectML; DirectML
    leaves the GPU mostly idle because ~880 shape nodes run on the CPU - fixing all dims with
    `with_dimension_override` measured only ~+10-20 %, left for later); `AudioEncoder::device()` can change to CPU
    after a DirectML run failure under `Auto`. Resampler: `Resampler::path()` reports `Approximate` for odd rates.
    For VC-12: model dir layout = `ModelFiles::in_dir`; `ClapModel::load` checks files + preprocessor config. For
    VC-22: ship DirectML.dll (1.15.4, 18.5 MB) next to vibecheck.exe, plus app-local msvcp140.dll, msvcp140_1.dll,
    vcruntime140.dll, vcruntime140_1.dll (per-user installer cannot run vc_redist elevated); without DirectML.dll the
    exe falls back to System32's copy (OS-versioned) and will not start if none exists.
- 2026-12-16 builder: merged main (VC-07 volumes, store schema v3); Cargo.lock conflict resolved as the exact union
  of both sides (no version changes). Gates on the merged tree: fmt ok; clippy -D warnings ok; cargo test --workspace
  = 165 unit (+1 ignored, VC-07's) + 19 audio + 14 parity + 3 ignored GPU (DirectML 2/2 rerun locally: pass);
  pnpm build ok; pnpm test 1/1.
- 2026-12-16 coordinator: Opus review confirmed **GO**, MERGE WITH FOLLOW-UPS (numbers reproduced). Gates re-run on merged main (165 + 19 + 14 parity). Merged. Test hardening (S1 skip-on-incomplete-models, S2 tokenizer fixture for CI, id validation, query length cap, low-rate resample guard, CI ort cache) done as follow-up branch agent/vc-04-followups.
- 2026-12-17 builder (follow-ups, branch agent/vc-04-followups): S1 a non-empty models dir must be complete
  (`golden::check_models_complete` lists every missing file and fails; an absent or empty dir still skips) and
  `VC_REQUIRE_MODELS=1` turns every model skip (and the tokenizer tests' fixture-only fallback) into a failure.
  S2 `fixtures/tokenizer/tokenizer.json` (Xenova c28f288, SHA-256 dc239041..., `binary` in .gitattributes,
  SOURCES.md) is asserted by hash and is the fallback for the token-id tests, so they run in CI. F1 `embed_ids`
  validates every sequence (length, ids in 0..vocab_size -> `ModelError::TokenOutOfRange`) before any run;
  `Engine::run` -> `run_batched` + `recovery`: on DirectML an out-of-memory error halves the batch (remembered,
  down to 1), only a device failure (DXGI 0x887A..., an error from the DML EP) or OOM at batch 1 moves `Auto` to
  the CPU, other runtime errors are returned; unit-tested with a fake backend. F3 `MAX_TEXT_CHARS` = 2,000 checked
  before tokenising; `TextTooLong { len, limit, unit: TextUnit }` (was `{ tokens, limit }`). Resampler rejects rates
  < 1 kHz and approximations > 1000 ppm (`AudioError::UnsupportedSampleRate`; a scan of 1 kHz..5.6 MHz found none
  over). CI caches `~/AppData/Local/ort.pyke.io` keyed on the ort-sys version. Tests: 210 unit + 19 audio + 15 parity
  (models present: all run; `VC_MODELS_DIR`=empty dir: 5 model tests SKIP, 3 tokenizer tests run on the fixture;
  `VC_REQUIRE_MODELS=1` + empty dir: 8 fail as intended; partial dir: 8 fail listing missing files) + 3 ignored
  (DirectML 2/2 rerun locally: pass, same numbers). Gates: fmt, clippy -D warnings, test, pnpm build, pnpm test 1/1.
- 2026-12-17 builder: merged main (VC-25 archives; `ArchiveError` wraps `AudioError` non-exhaustively, so the new
  `UnsupportedSampleRate` needs no change there). Gates on the merged tree: fmt ok; clippy -D warnings ok; cargo test
  --workspace = 260 unit (+3 ignored) + 19 audio + 15 parity + 3 ignored GPU; same three model-dir modes rechecked;
  pnpm build ok; pnpm test 1/1.
