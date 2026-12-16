---
id: VC-25
title: Archives: zip + one-level nested zip reading, spool, junk filter, extract cache, grouping rules
status: todo
milestone: M1
model: claude-opus-5-5
effort: high
depends-on: [VC-05, VC-06]
branch: agent/vc-25-archives
---

## Goal
Read audio straight out of the owner's zips (including zips inside zips) without writing to the library drive, and
provide the pure grouping rules (songs, takes, pack, kind) the scanner uses.

## Scope
- `vc-core::archive` using the `zip` crate (deflate, deflate64, stored, bzip2, zstd, lzma as available; Zip64).
  - List entries from the central directory: path, size, CRC32, compression, encrypted flag. Apply the junk filter.
  - Stream an entry's bytes to the audio decoder (VC-06) and verify CRC32 while reading.
  - **One level of nesting:** an inner `.zip` entry is spooled to `%LOCALAPPDATA%\VibeCheck\spool\` (stream copy, CRC
    checked), opened as a zip, and deleted after use. Deeper nesting and encrypted entries -> typed "skipped" errors.
  - Free-space check before spooling; clear error if the internal drive is short of space.
- **Extract cache** `%LOCALAPPDATA%\VibeCheck\extracted\`: extract a location (zip or nested) to a stable cache path
  keyed by `(size, crc32)` + original file name (so DAWs see a sensible name); LRU eviction above the size limit
  (default 10 GB, configurable); for nested locations keep the spooled inner zip in the cache too so later plays from the
  same pack are instant; progress callback for "Preparing pack..."; safe under concurrent requests.
- `extract_to(location, dest_dir)` for permanent copies.
- **Grouping rules** (pure functions + unit tests, used by VC-09), per PLAN section 4:
  - songs: same folder + stem + version suffix (`Main`, `Intensity N`, `Cut N`, `Version N`), only when a `Main` exists;
  - take groups: same folder + stem differing only by a trailing take letter/number;
  - pack: parent of the song folder / file folder, fallback outer zip name, strip `-<13-digit timestamp>` suffixes;
  - kind: SFX if pack name contains `SFX`, `Sound FX` or `VO`, else Music if duration >= 30 s, else SFX.
- Test fixtures (add to `fixtures/archives/`, built by a script from the CC0 clips): flat zip, zip-in-zip, zip with
  `__MACOSX/` + `._*.wav` + PDF + `.DS_Store`, an encrypted zip, a 3-level nested zip, an Ovani-style song folder
  (`X Main.wav`, `X Intensity 1.wav`, `X Intensity 2.wav`, `X Cut 30.wav`, `X Cut 60.wav`), SFX takes (`Hit A/B/C`),
  and `... Loop.wav` SFX without a Main.

## Acceptance
- Tests for all fixture cases; grouping tests include real Ovani names from PLAN section 7 (e.g.
  `80s Music Pack Vol. 2/Neon Mall (RT 4.142)/80s Vol2 Neon Mall Intensity 1.wav`, `Hooves Grass Loop.wav`,
  `Sword Combo A.wav`, `Ambient Music Pack Vol. 4-1705714678028.zip`).
- Read-only smoke test against `E:\Ovani Music` (list + group, no writes), reporting counts of songs, versions, take
  groups and SFX, and the time to list all zips. Never write to `E:`.

## Log
- 2026-12-16 created after surveying the owner's library.
- 2026-12-16 coordinator (VC-06 review): pass zip-root-relative entry paths to audio::should_index (absolute paths with a __MACOSX ancestor count as junk); .zip entries are not audio — use your own is_zip check but still apply is_junk_path (skip __MACOSX/x.zip, ._x.zip); spool inner zips to a file with io::copy, never via load_reader (1 GiB cap); cross-check central-directory CRC32 against LoadedSource.crc32.
- 2026-12-16 coordinator: owner chose **vendor pack** (PLAN §4 updated): pack = the (inner) zip the file came from, or for loose files the nearest ancestor folder named like a pack ('… Pack', '… Pack Vol. N'), else old rule; never a category sub-folder; kind SFX if any ancestor folder/zip name contains SFX / Sound FX / VO. Goes into the fix round.
