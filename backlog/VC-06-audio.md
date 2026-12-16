---
id: VC-06
title: Audio: symphonia decode (from any byte source), resample, windowing, tags, CRC32
status: todo
milestone: M1
model: claude-sonnet-5-5
effort: high
depends-on: [VC-01]
branch: agent/vc-06-audio
---

## Goal
Turn any supported audio, whether a loose file or a stream out of a zip entry, into 48 kHz mono windows plus metadata, robustly.

## Scope
- `vc-core::audio` with `symphonia` (wav, mp3, flac, ogg/vorbis, aiff, isomp4 + aac + alac).
- Decode from a generic source: a file path **or** a `Read` stream / in-memory buffer (zip entries come from VC-25; deflate
  streams are not seekable, so support decoding from a buffered non-seekable source; WAVs up to ~35 MB fit in memory).
- Downmix to mono, resample to 48 kHz behind one function so VC-04's chosen resampler is used (coordinate via Logs).
- Windowing per PLAN section 4: <= 15 s whole clip; else 10 s windows on a 10 s stride, cap 24 spread evenly; return
  `start_sec` per window. Stride/cap configurable.
- Duration, sample rate; tags (title, artist, album, BPM) via symphonia metadata or `lofty`.
- CRC32 (`crc32fast`) of a loose file computed while reading it (single pass with decode when possible).
- Supported-extension list and the **junk filter** shared with VC-25 (`__MACOSX/`, `._*`, `.DS_Store`, non-audio).
- Every failure is a typed error, never a panic.

## Acceptance
- Tests over all `fixtures/audio` formats from both a path and a byte stream; corrupt, zero-length and AppleDouble `._x.wav`
  files handled (junk is filtered, not an error); window counts/starts for short, medium and long synthetic signals.

## Log
- 2026-12-16 created.
- 2026-12-16 coordinator: fingerprint replaced by size + CRC32 (PLAN section 4); decode from streams added for zips.
