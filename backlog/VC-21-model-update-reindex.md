---
id: VC-21
title: Model update prompt + background re-index + atomic swap
status: todo
milestone: M4
model: claude-opus-5-5
effort: high
depends-on: [VC-12, VC-13]
branch: agent/vc-21-model-update-reindex
---

## Goal
Move a library to a new model revision without ever mixing vectors or losing search.

## Scope
- Detect when the manifest's pinned model id/revision differs from the active one in `meta`.
- Prompt (Update / Later) with size and "your library will be re-indexed".
- Download new model; re-index all online roots under the new model id in the background while search keeps using the old
  model; offline roots are re-indexed when they reconnect (track per-root completion).
- Swap the active model atomically when complete (or when the user chooses "switch now, re-index offline drives later";
  results from un-reindexed roots are hidden until done). Delete old vectors and model files after swap.

## Acceptance
- Tests: two fake model ids, search never mixes, swap is atomic, interrupted re-index resumes.

## Log
- 2026-12-16 created.
- 2026-12-17 coordinator (VC-12 review): ModelManager has no API to delete an old model dir — add one behind the per-model Busy guard; a new revision = new manifest entry with a new dir/id.
- 2026-12-17 coordinator (VC-09 review): grouping/pack rule changes never reach unchanged zips/groups (skip-unchanged) — add a rules version in meta that forces a re-plan when grouping rules change (same mechanism as a model change re-index).
- 2026-12-17 coordinator (VC-13b+16 review): startup auto-rescan loads the audio encoder even when every file is unchanged and keeps that GPU memory for the session — load lazily only when something needs embedding, unload after the scan.
