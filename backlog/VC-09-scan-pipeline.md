---
id: VC-09
title: Scan job queue + pipeline: archives, dedupe, songs/versions, cancel/resume, prune
status: todo
milestone: M1
model: claude-opus-5-5
effort: high
depends-on: [VC-04, VC-06, VC-07, VC-08, VC-25]
branch: agent/vc-09-scan-pipeline
---

## Goal
Index large libraries of loose files and zips on slow external drives safely and incrementally, embedding each
song's Main audio once.

## Scope
- `vc-core::scan`: backend-owned job queue (one scan at a time, others queued, dedupe same root).
- **Plan phase (cheap, no decode):** walk the root (junk filter), list zip entries via VC-25 (central directory gives
  size + CRC32 for free; spool inner zips only when their container is new/changed), compute CRC32 of new/changed loose
  files, build songs/versions per PLAN section 4 (stem + version suffix; Main or longest is representative), derive pack
  and kind. Unchanged containers `(size, mtime)` are skipped without opening.
- **Embed phase:** only representative (Main) audio whose `(size, crc32)` has no embeddings for the active model.
  Identical audio found in several locations is embedded once.
- Pipeline: one reader thread per physical volume (sequential reads) -> decode/resample pool (~half the cores) ->
  single inference thread batching ~32 windows -> writer (SQLite commit per audio + search matrix append). Bounded channels.
- Pruning per PLAN section 4: locations only when the volume is online and the root exists; vanished root on an online
  volume -> `RootMissing` state awaiting user confirmation; audio with no locations is garbage-collected.
- Cancel stops after the current item; closing mid-scan is safe; a new scan resumes cheaply. Spool files cleaned on
  start-up and after use.
- Progress events (phase, processed, total, skipped, duplicates, errors, current item) throttled to <= 10/s; per-item
  errors to `scan_errors` (junk is never an error).
- Search works during scans (matrix updated incrementally).

## Acceptance
- Integration tests on fixtures with a temp root: first scan; no-op rescan opens no zips; modified loose file; zip
  replaced; moved file / renamed zip keeps embeddings; same audio loose + in zip + in nested zip embedded once with 3
  locations; versions grouped with only Main embedded; deleted file pruned; offline volume never pruned; vanished root
  asks; cancel mid-scan then resume; corrupt files counted; junk not counted.
- Throughput on the owner's library is measured in VC-11, not here.

## Log
- 2026-12-16 created.
- 2026-12-16 coordinator: reworked for archives, dedupe and songs after surveying the owner's library.
- 2026-12-16 coordinator (VC-05 review): use store's scan contract — record_track (audio + first location atomically), mark_locations_seen / mark_container_seen / mark_subtree_seen on every error path, finish_root_scan before prune_unseen (never after cancel). Consume PruneReport/GcReport deleted ids to update the in-memory matrix. Handle headless songs (see VC-07 log).
