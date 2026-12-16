---
id: VC-06
title: Audio: symphonia decode (from any byte source), resample, windowing, tags, CRC32
status: done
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
- 2026-12-16 builder (Sonnet 5.5): implemented `vc-core::audio` (error, junk, source, decode, resample, window, tags, mod). symphonia 0.6.1 (`all` features; note the 0.6 API differs from 0.5) + lofty 0.26 tags + crc32fast + thiserror; `hound` dev-dep. Inputs are buffered (`load_file`/`load_reader` hash CRC32 in the same pass; default cap 1 GiB / 1 h decoded) so non-seekable zip streams work; `analyze_file` / `analyze_reader` / `analyze_loaded` are the entry points (`load_*` first when the caller wants size+CRC32 before decoding). Decoder panics are caught and become `AudioError::Corrupt`.
- Resampler (for VC-04): own polyphase windowed-sinc (Kaiser beta 10, 32 zero-crossings/side, 0.97 roll-off, rational L/M phases, unity DC gain, zero-delay). NOT bit-exact with soxr/librosa. Single swap point is `audio/resample.rs` (`resample()` and `Resampler::process_range`, which renders only the needed windows). Document of the algorithm is in that file's header.
- Windowing decisions beyond the ticket: a trailing partial window is kept if >= 5 s (`min_tail_secs`), else dropped; when the 24-cap applies, windows are 24 full-length windows with starts evenly spread from 0 to (duration - 10 s), so the last window ends at the track end. Starts are exact sample offsets at 48 kHz.
- Junk filter: `audio::should_index(&str)` (+ `should_index_path`, `is_junk_path`, `has_supported_extension`, `SUPPORTED_EXTENSIONS` = wav mp3 flac ogg aif aiff m4a). Splits on `/` and `\`, case-insensitive `__MACOSX`, `._*`, `.DS_Store`; mp4/aac/opus are not indexed. For VC-25.
- Fixtures: VC-02 not landed. Wrote 7 tiny ffmpeg-generated vectors (1 s, 440/660 Hz stereo, tagged; wav, flac, mp3, ogg, aac m4a, alac m4a, aiff 22.05 kHz) to `crates/vc-core/tests/data/` (origin documented in its README.md) plus synthetic hound WAVs at test time. `fixtures_dir_if_present` iterates `fixtures/audio/` when it exists (path and 1-byte-drip stream must agree) and is skipped otherwise; it has not run against real clips.
- Tests: 30 unit + 16 integration in vc-core (all pass). Gates on the branch: fmt, clippy -D warnings, cargo test --workspace, pnpm build, pnpm test all green. Integration tests are slow-ish (~14 s) because vc-core compiles at opt-level 0 in dev (only dependencies get opt-level 3); consider `[profile.dev.package.vc-core] opt-level = 2` (shared Cargo.toml, not touched here).
- 2026-12-16 builder: merged main (VC-02 fixtures landed). `fixtures_dir_if_present` now runs over the real `fixtures/audio/` clips: 8 clips decode identically from path and 1-byte-drip stream, durations match the nominal length in the file name, window counts plausible; `corrupt_garbage.mp3` and `empty_zero_length.wav` are typed errors (`Unsupported`, `Empty`). Gates re-run on the merged tree: fmt, clippy -D warnings, cargo test --workspace (30 unit + 16 integration in vc-core), pnpm build, pnpm test (1) all green. VC-04 note: the committed `tests/data` vectors are independent of `fixtures/`.
- 2026-12-16 builder (Sonnet 5.5), fix round 1 after review (CHANGES REQUIRED): (B1) MP4 gapless trim: new `audio/mp4.rs` walks `moov/trak[soun]/edts/elst` + `mdhd`/`mvhd` timescales over the buffered bytes (fallback `iTunSMPB`), `decode.rs` drops `media_time` frames and truncates to `segment_duration`; bounds-checked, no-trim on any malformed box; every fixture and committed vector now decodes to exactly nominal frames (orchestra m4a 882,000; tone_aac 44,100) and tests assert exact counts. (B2) windowing per coordinator rule: <=15 s one whole window; longer = full 10 s windows on the stride grid + one end-aligned window (`start = n - W`) if remainder >= 5 s; >24 windows -> 24 evenly spread full windows; fitting to the 10 s model input stays VC-04's job. Follow-ups: sample cap fixed at `MAX_DECODED_SAMPLES` (3600 x 48,000) regardless of rate, early `TooLong` from declared `num_frames`, reserve capacity from `num_frames` and a size hint (`load_reader_with_hint`), `max_duration_secs` NaN/<=0 -> `InvalidConfig`; `catch_unwind` without `AssertUnwindSafe`, panic payload in the `Corrupt` message; peak > 1.0 test (orchestra mp3) and over-range float WAV test; root `Cargo.toml`: `[profile.dev.package.vc-core] opt-level = 2`, `panic = "unwind"` comment; `tags.rs` no longer merges the primary tag twice. Gates on the merged tree: fmt, clippy -D warnings, cargo test --workspace (96 vc-core unit + 19 audio integration, 0 failed), pnpm build, pnpm test (1) all green. Status stays `review`.
- 2026-12-16 coordinator: Opus review CHANGES REQUIRED (M4A gapless, windowing rule) → fixed in 00c8610 (all fixtures exact frame counts; end-aligned tail rule; memory caps; dev opt-level 2). Gates re-run on merged main (96 unit + 19 integration). Merged. Later: AIFF/WAV/M4A tmpo tag tests; follow-ups for VC-04/09/25 logged on those tickets.
