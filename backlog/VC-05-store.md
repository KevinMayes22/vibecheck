---
id: VC-05
title: Store: schema, migrations, float16 vectors, model id
status: todo
milestone: M1
model: claude-sonnet-5-5
effort: high
depends-on: [VC-01]
branch: agent/vc-05-store
---

## Goal
SQLite persistence for volumes, roots, tracks, window embeddings, stars and scan errors.

## Scope
- `vc-core::store`: `rusqlite` bundled, WAL, foreign keys on, numbered migrations, synchronous API.
- Tables (names indicative):
  - `volumes(id, volume_guid, serial, label, last_seen_at)`
  - `roots(id, volume_id, rel_path, display_path, added_at, last_scanned_at)`
  - `tracks(id, root_id, rel_path, file_name, subfolder, size, mtime, fingerprint, duration_sec, sample_rate, title, artist,
    album, bpm, created_at, updated_at)`, unique `(root_id, rel_path)`, index on `fingerprint`
  - `embeddings(track_id, model_id, window_idx, start_sec, vector BLOB)` (float16 x 512), PK `(track_id, model_id, window_idx)`
  - `stars(track_id, starred_at)`, `scan_errors(id, root_id, rel_path, error, at)`, `meta(key, value)`
- API: CRUD; move-track (fingerprint match -> update `root_id/rel_path`); bulk-load all vectors for a model id; delete root
  cascading; absorb-root (re-parent tracks when a parent root is added, rewriting rel paths).
- float16 via the `half` crate; document the little-endian blob layout.

## Acceptance
- Tests: migration from empty, vector round-trip, absorb-root keeps embeddings and stars, cascade delete, move-track.

## Log
- 2026-12-16 created.
