---
id: VC-02
title: CC0 fixture clips + tools/ Python environment
status: done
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
- 2026-12-16 built (Sonnet 5.5). 8 real clips cut/transcoded from 5 CC0 works on Wikimedia Commons (licence verified via the
  Commons API + file page wikitext) + 1 corrupt (random bytes behind an ID3 header) + 1 zero-byte file; 4.70 MB total.
  Sources/transcodes in `fixtures/audio/SOURCES.md`. Installed uv 0.13.16 (`python -m pip install --user uv`; invoked as
  `python -m uv` because Scripts dir isn't on PATH). `tools/pyproject.toml` pins exact versions (torch 2.14.1 CPU index,
  transformers 5.20.2, onnx/onnxruntime 1.23.2, optimum 2.3.1, librosa 0.11.0, soundfile 0.14.0, numpy 2.2.6) + `uv.lock`.
  `uv sync` OK; `uv run python -c "import transformers, onnxruntime"` OK.
- Deviations: no genuinely acoustic/upbeat CC0 clip was verifiable; guitar solo (rock-ish, F# minor) stands in. The "orchestral"
  clip is a 1909 Edison cylinder recording (noisy, band-limited). Fixtures carry no user tags (encoder tag only) - VC-06 needs
  a tagged fixture it must add itself.
- 2026-12-16 fix round 1 (Sonnet 5.5): coordinator accepted public domain (PDM 1.0) in place of CC0 for clip O (Spring Song);
  D/O licence review marked pending (FMA page is the evidence); Commons SHA-1s recorded (re-verified via API); 6 s 24-bit FLAC
  replaced by a 20 s mono 48 kHz 16-bit FLAC (A); over-range MP3 and end-moov M4A documented. Fixtures now 4.32 MB. Status: review.
- 2026-12-16 coordinator: Opus review CHANGES REQUIRED (licence wording, source SHA-1s, FLAC) → fixed in 0271274; gates re-run; merged to main. Follow-up for VC-03: store decoded 48 kHz mono samples as .npy in fixtures/golden so mel parity is isolated from decoder differences.
