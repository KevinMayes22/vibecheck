---
id: VC-02
title: CC0 fixture clips + tools/ Python environment
status: todo
milestone: M0
model: claude-sonnet-5-5
effort: medium
depends-on: [VC-01]
branch: agent/vc-02-fixtures-tools-env
---

## Goal
Small, legally clean audio fixtures and a reproducible Python env for offline tooling.

## Scope
- ~10 short **CC0** clips in `fixtures/audio/` (< 5 MB total) covering WAV (16/24-bit), MP3, FLAC, OGG, AIFF, M4A (AAC),
  mono + stereo, 44.1/48 kHz, one <= 15 s clip, one > 60 s clip, plus one deliberately corrupt file and one zero-length file.
  Contrasting moods (upbeat acoustic, dark ambient, synth pulse, orchestral) so ranking sanity tests are possible.
  Transcoding a CC0 source into other formats is fine (licence carries over).
- `fixtures/audio/SOURCES.md`: per file, origin URL, author, licence, any transcoding done.
- `tools/pyproject.toml` managed with `uv` (install uv if absent): pinned `torch` (CPU wheel is fine), `transformers`,
  `onnx`, `onnxruntime`, `optimum` if useful, `librosa`, `soundfile`, `numpy`. `tools/README.md` with setup commands.

## Acceptance
- Every fixture has a verifiable CC0 source in SOURCES.md. No unverifiable licences.
- `uv sync` in `tools/` succeeds; `uv run python -c "import transformers, onnxruntime"` works.

## Log
- 2026-12-16 created.
