---
id: VC-25
title: Archives: zip + one-level nested zip reading, spool, junk filter, extract cache, grouping rules
status: done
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
- 2026-12-16 builder: added `vc-core::archive` (zip crate 9.9, stored/deflate/deflate64/bzip2/zstd/lzma/xz, Zip64; fs4 for
  free space). `ZipReader` lists from the central directory (path, size, CRC32, method, encrypted, mtime) with junk
  counted not listed (`is_junk_path` on zip-root-relative paths, `.zip` entries via own `is_zip_path`, `__MACOSX/x.zip`
  and `._x.zip` are junk); `load_entry`/`analyze_entry` stream through a size+CRC verifying reader and cross-check
  `LoadedSource.crc32`. `Spool` copies inner zips with `io::copy` after a free-space check, deletes on drop
  (`clear_stale` for crash leftovers); inner-of-inner zips -> `TooDeep`, encrypted -> `Encrypted` (`is_skipped()`).
  `ExtractCache` (audio/<size>-<crc>/<name>, packs/<size>-<crc>.zip, tmp/), LRU by mtime, progress stages
  PreparingPack/Extracting, per-file busy set, `extract_to` never overwrites. `archive::grouping`: songs, takes, pack,
  kind as pure functions. No store change, no migration.
- 2026-12-16 builder: fixtures are built at test time from the CC0 clips (`fixtures/archives/README.md`), not committed
  as zip binaries. Deflate64/LZMA decode is enabled but untested (the zip crate cannot write them).
- 2026-12-16 builder: gates: fmt ok, clippy -D warnings ok, cargo test --workspace ok (vc-core 138 passed incl. 42
  archive, 1 ignored = smoke; audio integration 19), pnpm build ok, pnpm test 1 passed.
- 2026-12-16 builder: read-only smoke vs E:\Ovani Music (`archive::smoke`, spool in %TEMP%): 130 zips listed in 0.40 s
  (0 failures), 47 inner zips spooled (28,013 MiB in 215 s, spool empty after), 0 too deep, 0 encrypted, all Deflated;
  15,375 entries; junk in zips 17,444, other non-audio 3,970; loose: 5,028 audio, 4,858 junk. Distinct zip audio by
  (size, crc32): 9,397 (nested content fully duplicates the Extracted on-disk inner zips). Groups: on-disk zips 391
  songs (+1,558 versions), 1,864 take groups (6,493 takes), 1,380 singles; nested 220 songs (+878), 1,056 take groups
  (3,650), 758 singles; loose 171 songs (+680), 839 take groups (3,019), 1,158 singles.
- 2026-12-16 builder: OPEN QUESTION for coordinator/owner (not changed, PLAN is settled): the literal pack rule ("file's
  folder if not in a song") gives SFX packs the category subfolder (`Loops`, `Sword`, `Coins`, ...; 326 pack names),
  so 0 files land in an SFX-named pack and the kind rule falls back to duration for all ~14k SFX files (long SFX loops
  and ambiences >= 30 s become Music). Suggested fix: pack = top folder inside the (inner) zip, else zip name; and/or
  test `pack_is_sfx` on every ancestor folder and zip name. One function each in `grouping.rs`.
- 2026-12-16 builder: merged main (VC-07; only Cargo.lock conflicted, resolved by taking main's and letting cargo re-add
  zip/fs4). Gates on the merged tree: fmt ok, clippy ok, cargo test --workspace ok (vc-core 182 passed, 2 ignored =
  archive smoke + VC-07 real-path probe; audio integration 19), pnpm build ok, pnpm test 1 passed.
- 2026-12-16 coordinator: owner chose **vendor pack** (PLAN §4 updated): pack = the (inner) zip the file came from, or for loose files the nearest ancestor folder named like a pack ('… Pack', '… Pack Vol. N'), else old rule; never a category sub-folder; kind SFX if any ancestor folder/zip name contains SFX / Sound FX / VO. Goes into the fix round.
- 2026-12-17 builder (fix round 1): B1 `parse_take` slices after the separator's UTF-8 length (NBSP/U+2003/U+3000
  tested in `parse_take` and `group_folder`). F2 `#` is no longer a take separator (`Happy Acoustic #1..#16` stay 16
  singles). Owner decision: `grouping::ancestors` + `pack_of` (song -> parent of song folder; else nearest ancestor named
  `... Pack` or SFX-named; else top folder inside the innermost zip, that zip, the file's folder, the root name;
  timestamps stripped) and `kind_for(ancestors, secs)` (any SFX-named ancestor -> SFX, else duration);
  `pack_for_path` removed. F1 cache fills create `audio/<size>-<crc>/` only right before the rename (removed again if
  the rename fails) and eviction prunes empty content dirs. F4 entries > 64 MiB declared with > 50:1 ratio ->
  `ArchiveError::SuspiciousRatio` (skipped). F5 a fill short of space evicts LRU files first (only if the cache holds
  enough to cover the shortfall), then re-checks. F7 `TempFile` guard exists before the copy starts (panic mid-copy
  leaves no `.part`). F9 `MAX_NAME_CHARS` 120; `CONIN$`, `CONOUT$`, `COM¹²³`/`LPT¹²³` reserved.
- 2026-12-17 builder: pack rule note: PLAN says "the inner zip for nested entries", the brief says "nearest pack-like or
  SFX-named ancestor"; both agree on nearest-of-either, so nested Ovani SFX packs are named by their inner zip
  (`Fire SFX`, not the store name `Fire Sound FX Pack Vol. 1`). Nested and `Extracted\` copies of a pack always agree.
- 2026-12-17 builder: E:\ smoke (read-only, spool in %TEMP%, empty after): 130 zips + 47 inner zips, 0 failures, 0
  suspicious-ratio entries; 145 distinct pack names; every on-disk Ovani zip and its `Extracted\` copy maps to exactly
  one pack (only the loose non-Ovani `Game Music\` bundles map to several). Kinds (WAV-header durations): on-disk zips
  9,822 files = 7,223 SFX by name / 1,951 Music / 648 SFX by duration; nested 5,506 = 3,758 / 1,100 / 648; loose 5,028 =
  3,465 / 1,383 / 36 (+144 non-WAV, duration not estimated). Groups: zips 391 songs (+1,558), 1,864 take groups
  (6,493), 1,380 singles; nested 220 (+878), 1,056 (3,650), 758; loose 171 (+680), 815 (2,877), 1,300 (24 fewer take
  groups than before: `#` dropped). Open for the owner: Ovani footstep plugins resolve to their inner zip's top folder
  (`Content` for Unreal, `AutoFootStepsPlugin_0.0.5` for Godot); loose non-Ovani `Game Music\<bundle>\<pack>\WAV\`
  gives format folders (`WAV`, `WAVE (Looped)`, `NEW VERSION`) as packs, and `cosmosmusicpack`-style names do not
  count as `... Pack` (one word).
- 2026-12-17 coordinator: review CHANGES REQUIRED → fix round e022a17 (NBSP panic, vendor pack + ancestor SFX kind, # dropped, cache cleanup, ratio cap). Gates re-run on merged main (255 + 19 + 14). Merged. Owner: cosmetic pack-name edges fixed later.
