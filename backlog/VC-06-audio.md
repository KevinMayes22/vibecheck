---
id: VC-06
title: Audio: symphonia decode, resample, windowing, tags, fingerprint
status: todo
milestone: M1
model: claude-sonnet-5-5
effort: high
depends-on: [VC-01]
branch: agent/vc-06-audio
---

## Goal
Turn any supported file into 48 kHz mono windows plus metadata, robustly.

## Scope
- `vc-core::audio` with `symphonia` (wav, mp3, flac, ogg/vorbis, aiff, isomp4 + aac + alac).
- Downmix to mono, resample to 48 kHz behind one function so VC-04's chosen resampler is used (coordinate via Logs).
- Windowing per PLAN section 4: <= 15 s whole clip; else 10 s windows on a 10 s stride, cap 24 spread evenly; return
  `start_sec` per window. Stride/cap configurable.
- Duration, sample rate; tags (title, artist, album, BPM) via symphonia metadata or `lofty`.
- Fingerprint: fast hash (`blake3` or `xxhash`) of size + first 64 KB + last 64 KB, no full decode.
- Supported-extension list. Every failure is a typed error, never a panic.

## Acceptance
- Tests over all `fixtures/audio` formats; corrupt and zero-length files return errors; window counts/starts tested for
  short, medium and long synthetic signals.

## Log
- 2026-12-16 created.
