---
id: VC-05
title: Store: schema, migrations, audio/locations/songs, float16 vectors, model id
status: todo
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
