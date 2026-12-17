---
id: VC-21
title: Model update prompt + background re-index + atomic swap
status: done
milestone: M4
model: claude-opus-5-5
effort: high
depends-on: [VC-12, VC-13]
branch: agent/vc-21-model-update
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
- 2026-12-17 builder (Opus 5.5): built on `agent/vc-21-model-update` (the branch the coordinator named; front matter says `agent/vc-21-model-update-reindex`).
  - Store **migration v5** (`schema_v5.sql`): table `root_index (root_id PK -> roots ON DELETE CASCADE, model_id, rules_version, completed_at)`; active / target model as `meta` keys `active_model(_revision)`, `target_model(_revision)`. main had v4 only (VC-20 not merged yet): if VC-20 lands a v5 first, renumber this file to the next free number (it only creates a table, so order does not matter).
  - `vc_core::reindex`: `init_active_model` (pre-VC-21 library -> manifest default recorded; an active model with no vectors is replaced silently), `IndexStatus` (offer, scan model = target once downloaded else active, roots to scan, target / online completion, offline pending). `archive::grouping::RULES_VERSION = 1`.
  - Scan: `AudioEmbedder::begin_scan` (the app's encoder follows the scan model per scan); a root recorded with an older rules version (or none) re-plans: unchanged zips are opened, unchanged groups recommitted with current pack / kind rules, nothing re-embedded; every completed scan records model + rules for its root. A scan already embeds whatever lacks vectors for its model, so a scan with the new model is the re-index and an interrupted one resumes.
  - Search: `SearchIndex::ensure_model` / `SearchError::ModelMismatch`; `SharedIndex::reload_with` loads the new index under the updater, commits the swap to the store and takes the engine lock in `install`, then replaces the index: index and text encoder switch together. The app tags every query (and recent search) with its encoder's model; a mismatch is refused (`EngineLoading` / `StaleSearch`), never ranked.
  - `ModelManager::delete_model` behind the per-model Busy guard (manifest doc: a new revision = new entry with new id/dir, keep the old entry for a release).
  - App: `Core.active` from meta; commands `model_update_state/start/later/switch_now`, event `ModelUpdateChanged`, `LibraryChange::ModelSwapped`; re-index work queued at startup, after the download, after each completed scan and on reconnect (roots the user cancelled are left alone until scanned by hand); auto swap when every root is done, "Switch now" when only offline roots are left (their tracks have no new vectors, so they are hidden until re-indexed on reconnect); after a swap old vectors (any model but active/target, also at startup) and the old model's files are deleted. Audio encoder: no longer loaded at enqueue; built by the first batch that needs it, dropped when the queue drains (VC-13b+16). UI: `UpdateBanner` (workspace + Settings).
  - Tests: vc-core `scan::tests::reindex` (5: two fake model ids, interrupted re-index resumes, search never sees the other model, failed install keeps the old index, concurrent searchers see one whole model, offline root re-indexed on reconnect, rules bump re-plans kinds without embedding), store (4), models (1); app `core::tests::update` (7); frontend `update.test.tsx` (4).
  - Gates on the merged tree (main @ dd39b26 merged): fmt ok; clippy -D warnings ok; `VC_REQUIRE_MODELS=1 cargo test --workspace` 459 passed / 8 ignored / 0 failed (models from `D:\src\Vibecheck\models`); pnpm build ok; pnpm test 102 passed; `pnpm tauri build --debug --no-bundle` ok.
  - Not verified: a real two-model swap end to end (needs a second real model revision; the swap's text-encoder load is covered only by the failure path with fake models).
- 2026-12-17 coordinator: Opus review MERGE WITH FOLLOW-UPS; real two-model swap probe passed (151 concurrent searches, 0 mixed, old vectors deleted only after swap); v5 migration verified on the E:\ smoke DB; rules re-plan relabels kinds without re-embedding. Gates re-run on merged main (vc-core 356, vibecheck 63; pnpm 102). Merged.
