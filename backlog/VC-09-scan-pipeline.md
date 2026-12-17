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
- 2026-12-16 coordinator (VC-05 review r3 follow-ups — the store's first real consumer fixes these in vc-core::store, as a schema v3 migration where needed):
  F1 cross-root stale copy + cancelled move loses content: always set (orphaned_root_id, orphaned_gen) when re-pointing away from an audio; in gc_audio_ids skip candidates marked by a different root (pass the current root; remove_container/remove_location take it from the row).
  F2 add `CREATE INDEX audio_orphaned ON audio(orphaned_root_id) WHERE orphaned_root_id IS NOT NULL` (v3).
  F3 Main changing content in place loses the star: when a song spec moves every non-main member out of a song, transfer that song's star (as groups.rs 'emptied by the move' path) or pick it as fallback target.
  F4 upsert_group B4 no-op returns the first member's holder — callers must not assume it holds every member; decide when gc_orphans runs (e.g. startup with no scan).
  Reviewer probe tests (8, incl. F1/F3 repro) saved at D:\src\Vibecheck\.worktrees\_review-probes\vc05-probe-tests.rs (fn probe_*) — adopt as regression tests.
- 2026-12-16 coordinator (VC-06 review): bound decode→inference channels by **window count** (~64), not tracks (each AnalyzedAudio ≈ 40 MB of f32 windows); add a byte-budget semaphore so very large files decode one at a time; only decode-pool code calls the catch_unwind-guarded decoders. Use is_junk_path on directory names to skip walking __MACOSX.
- 2026-12-16 coordinator (VC-07): schema v3 is taken → the VC-05 F2 orphan index is v4. Set GroupSpec::source (Main/first member location). Always pass root_status(..).state.availability() to prune_unseen (Missing → ask; Offline/Unreadable/VolumeUnconfirmed → keep). Don't follow junctions/symlinks/mount points while walking. Use GcReport::demoted_group_ids (members then show in audio_missing_embeddings). Calls that may block on SMB: share(), root_statuses, refresh_volumes, RootsSnapshot::resolve, locate/dir_state on shares — run off the UI thread; call volumes::suppress_error_dialogs() in each worker thread. Tests can use FakeVolumes via vc-core feature test-util.
- 2026-12-16 coordinator (VC-25 review): call archive::Spool::clear_stale() at startup; dedupe with ZipEntry::identity() (size+CRC32 from the central directory) before reading entry data; record ArchiveError::is_skipped()/skip_error() as scan errors; entry mtime may be None — detect zip change from the outer zip (size, mtime); one zip can list the same path twice (find returns one) — locations need a uniqueness rule; use grouping::group_paths / pack_for_path / kind_for (vendor-pack rule, PLAN §4).
- 2026-12-16 coordinator (VC-04 review): F1 — Engine::run treats any DML Runtime error as device failure and moves to CPU for good; on VRAM OOM retry a smaller batch before switching device. F2 — set CPU session with_intra_threads(n) + with_intra_op_spinning(false) within the scan thread budget. Batch 32 fastest on DML (unfused ~80 w/s, larger ~59 w/s). Cheap throughput tries: two DML sessions on two threads; static batch dims (+10–20%) + DML graph capture; profiling once; batch 64. Record ResamplePath::Approximate in scan reports. MelExtractor::features on decode threads (Send+Sync), AudioEncoder::embed_features on the inference thread.
- 2026-12-17 coordinator (VC-08 review): after each per-track commit call search set_vectors then refresh_audio for **every member** of the upserted group (merges delete groups); apply_gc for every GcReport/PruneReport (refreshes touched + demoted); reload_catalog after a pack override change, remove_root, absorb; check embedding vectors are finite before replace_embeddings (DirectML fp16 overflow); build/load the search index at a WAL snapshot or on the writer thread.
- 2026-12-17 coordinator (VC-25 leftovers, cosmetic, owner OK to fix later): Ovani footstep plugin zips resolve pack to the inner zip's top folder ('Content', 'AutoFootStepsPlugin_0.0.5'); loose non-Ovani Game Music\<bundle>\<pack>\WAV\ gives format folders (WAV, 'WAVE (Looped)', 'NEW VERSION') as packs; one-word names like 'cosmosmusicpack' don't count as '… Pack'. Fix in archive::grouping::pack_for_path (skip format folders; case-insensitive 'pack' substring).
- 2026-12-17 coordinator (VC-08 r2 review — MUST adopt): run every search-index mutation through **one serialized index updater** (mutex separate from the search RwLock, or a single updater task): store commit → lock updater → set_vectors → read *_delta (read lock) → apply_delta (write lock) → unlock. Never read a delta before its commit, never apply out of read order, never hold a delta across another update (reproduced races: ghost member resurrected; new track vanishes after SQLite rowid reuse). Add a cheap guard in search: generation u64 bumped by every &mut method, stamped into CatalogDelta, apply_delta → Err(StaleDelta) on mismatch (reload_delta takes &self). Schema v4 (yours): add AUTOINCREMENT semantics to audio ids (or otherwise prevent reuse) — anything holding an AudioId across GC (now-playing, window_scores) is otherwise at risk. When upsert_location re-points a location, include the **old** audio in audio_delta too (stale roots/online until prune). Store replace_embeddings must refuse non-finite vectors and start_sec; search load should drop non-finite start_sec rows. Compaction (~0.1 s at 1.2M rows) runs inside set/remove/apply_delta under the write lock.
