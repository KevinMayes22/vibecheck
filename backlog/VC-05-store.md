---
id: VC-05
title: Store: schema, migrations, audio/locations/songs, float16 vectors, model id
status: done
milestone: M1
model: claude-sonnet-5-5
effort: high
depends-on: [VC-01]
branch: agent/vc-05-store
---

## Goal
SQLite persistence for volumes, roots, deduplicated audio content, its locations (loose / in zip / in nested zip),
songs and versions, window embeddings, stars and scan errors.

## Scope
- `vc-core::store`: `rusqlite` bundled, WAL, foreign keys on, numbered migrations, synchronous API.
- Tables (names indicative; see PLAN section 4):
  - `volumes(id, volume_guid, serial, label, last_seen_at)`
  - `roots(id, volume_id, rel_path, display_path, added_at, last_scanned_at)`
  - `containers(id, root_id, rel_path, size, mtime, parent_container_id NULL, entry_path NULL)` — on-disk zips and
    inner zips (inner zip = entry of a parent container). Lets a scan skip an unchanged zip without opening it.
  - `audio(id, size, crc32, duration_sec, sample_rate, title, artist, album, bpm)` unique `(size, crc32)` — content.
  - `locations(id, audio_id, root_id, kind loose|zip|nested, rel_path, container_id NULL, entry_path NULL, size, mtime)`
    unique per physical location; index on `audio_id`.
  - `groups(id, root_id, type song|takes|single, pack, name, kind music|sfx, main_audio_id)`;
    `group_members(group_id, audio_id, label, sort, embedded bool)`. A song's members are its versions (only Main
    embedded); a take group's members are its takes (all embedded). Groups with the same member set / same
    `main_audio_id` are the same group (dedupe across zip and extracted copies).
  - `embeddings(audio_id, model_id, window_idx, start_sec, vector BLOB)` (float16 x 512), PK `(audio_id, model_id, window_idx)`
  - `pack_overrides(root_id, pack, kind)`, `stars(group_id, starred_at)`, `scan_errors(id, root_id, location, error, at)`,
    `meta(key, value)`
- API: CRUD; preferred location for an audio id (loose > zip > nested, online roots first); delete location and garbage-
  collect audio with no locations (and its vectors); bulk-load vectors for a model id; delete root cascading; absorb-root
  (re-parent locations/containers when a parent root is added, rewriting rel paths).
- float16 via the `half` crate; document the little-endian blob layout.

## Acceptance
- Tests: migration from empty; vector round-trip; same audio in two locations stored once; removing one location keeps
  audio, removing the last deletes it and its vectors; preferred-location ordering; absorb-root keeps embeddings and
  stars; cascade delete; group dedupe (songs by main audio, take groups by members).

## Log
- 2026-12-16 created.
- 2026-12-16 coordinator: reworked for dedupe / archives / songs after surveying the owner's library.
- 2026-12-16 VC-05 builder (Sonnet 5.5): implemented `vc-core::store` (rusqlite 0.44 bundled, half, thiserror; WAL, FK on, numbered migrations via `user_version`, newer-schema refusal). Schema v1 per ticket plus `seen_gen` columns for safe pruning.
- 2026-12-16 Deviations: (1) `groups` and `pack_overrides` are content-level, not per root (no `root_id`), so a song seen via a zip and an Extracted copy, or via two roots, is one group with one star; every audio is in at most one group (`group_members.audio_id` UNIQUE). (2) Sizes are `i64` in the API (rusqlite has no u64 ToSql/FromSql). (3) `containers.size/mtime` are NULL until `complete_container`, so an interrupted zip scan is retried rather than skipped. (4) Added `prune_unseen(root, generation, RootAvailability)` which refuses unless `Available` (volume offline / root missing are refused and touch nothing), `begin_generation`, `mark_container_seen`, `mark_locations_seen`. (5) Store holds no online state: `preferred_location` takes an `is_online(VolumeId)` closure. (6) `upsert_group` never drops members; it moves members from other groups and deletes groups it empties (star transferred). (7) Rel paths are normalised to `/` and root nesting is case-insensitive; this is the only path logic and is in `store::relpath`.
- 2026-12-16 Gates on branch: `cargo fmt --all --check` ok; `cargo clippy --workspace --all-targets -- -D warnings` ok; `cargo test --workspace` 34 passed (32 new store tests, 2 existing); `pnpm build` ok; `pnpm test` 1 passed. All ticket acceptance tests covered (migration, vector round-trip, dedupe, location removal/GC, preferred ordering, absorb-root keeps embeddings+stars, cascade delete, song/take dedupe) plus prune safety, root nesting, atomic rollback.
- 2026-12-16 VC-05 fix round 1 (review CHANGES REQUIRED): B1 path docs now say container/loose/scan-error paths are relative to the owning root (only `Root.rel_path` is volume-relative). B2 `upsert_group` is type-aware (song > takes > single; song by `main_audio_id`, takes join a takes group sharing members, single already in a multi-member group or a song is a no-op; members only taken by an equal/higher rank and never another song's main; target shape re-validated). B3 `upsert_location` no longer GCs (orphans left to prune). R1 `atomic` uses a Drop guard (panic/early-return/RELEASE failure roll back). F1 `GcReport` carries deleted `audio_ids`/`group_ids` (PruneReport via `gc`). F2 `mark_subtree_seen`, `finish_root_scan` (+ `roots.completed_gen`; `prune_unseen` refuses any other generation), `record_track`. F5 absorb rewrites `scan_errors.location`. F6 `containers_root` index. F8 negative `user_version` is `Corrupt`. Not done (coordinator logs elsewhere): F3 headless songs, F4 deterministic pack, F7 scale benchmark.
- 2026-12-16 Gates after fix round 1: fmt ok; clippy -D warnings ok; `cargo test --workspace` 50 passed in vc-core (48 store, +16 new/changed); `pnpm build` ok; `pnpm test` 1 passed.
- 2026-12-16 VC-05 fix round 2 (review CHANGES REQUIRED, blocker B4): B4 `upsert_group` writes nothing and returns the holder when none of a new group's members can be placed (takes naming only versions of a stored song), so the caller's atomic unit is no longer rolled back. F-A GC is scoped: prune/`remove_root`/`remove_container` collect only audio that lost a location in that operation; audio left location-less by re-pointing is marked `orphaned_root_id`/`orphaned_gen` (migration v2) and collected only by a completed prune (generation >= mark) or removal of that root; marks follow absorbed roots and clear when the audio gains a location; `gc_orphans()` stays as the explicit global call. F-B a member flipping embedded 1->0 loses its embeddings. F-C prune error string fixed. F-D absorb of an empty scan-error location no longer yields `prefix/`; `finish_root_scan` refuses a generation newer than `scan_generation`; the one-member takes group quirk is documented on `upsert_group`. F-E inner-panic test. relpath module doc corrected. Atomic guard tracks depth and runs `ROLLBACK` at the outermost level if the batch left a transaction open.
- 2026-12-16 Gates after fix round 2: fmt ok; clippy -D warnings ok; `cargo test --workspace` 60 passed in vc-core (10 new); `pnpm build` ok; `pnpm test` 1 passed.
- 2026-12-16 coordinator: 3 Opus review rounds (CHANGES REQUIRED ×2 → MERGE WITH FOLLOW-UPS). Gates re-run on merged main (60 tests). Merged. Remaining follow-ups logged on VC-09.
