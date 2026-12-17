---
id: VC-20
title: Drive reconnect + startup auto-rescan, setting toggle
status: done
milestone: M4
model: claude-sonnet-5-5
effort: medium
depends-on: [VC-16]
branch: agent/vc-20-auto-rescan
---

## Goal
The library stays fresh without the user thinking about it.

## Scope
- On app start, queue a rescan for each online root; on `RootOnline`, queue a rescan for that root.
- Setting "Auto-rescan on start and drive connect" (default on). Debounce flapping drives.
- UI: sidebar indicator flips online/offline live; rescans appear in the queue.

## Acceptance
- Tests with the fake volume provider; manual USB unplug/replug note in Log.

## Log
- 2026-12-16 created.
- 2026-12-16 coordinator (VC-07): startup = refresh_volumes (collect .proposed) → root_statuses for initial state (watcher's first poll is a silent baseline) → RootWatcher::spawn(Arc::new(SystemVolumes), || RootsSnapshot::load(..), DEFAULT_POLL_INTERVAL); on each RootOnline call refresh_volumes again. RootOffline is debounced (2 polls). Rebind proposals (RootUnconfirmed event / VolumeRefresh::proposed / RootAdded::RebindProposed) need a user prompt 'Is {label} at {base_path} the same disk as before?' → yes: confirm_rebind(volume_id, key) (+ re-run add_root if from an add); no during add: add_root_with(.., SerialMatch::NewVolume); otherwise leave Unconfirmed (readable, never pruned). Blocking calls (root_statuses, refresh_volumes, resolve, share()) must run off the UI/command thread; RootWatcher stop waits ≤ 2 s then detaches.
- 2026-12-17 coordinator (VC-09 review): content whose single decode failed leaves its other copies stored without vectors → that zip is re-opened and the error re-recorded every rescan; identical content twice in one group makes group_unchanged false → group re-upserted every rescan (no decode). Fix for cheap rescans.
- 2026-12-17 coordinator (VC-18 review): splice-strip best tick matches its window by exact float equality on start_sec (SpliceStrip.tsx) — use a tolerance.
- 2026-12-17 coordinator (VC-13b+16 review): root_add detaches absorbed roots from the queue only after add_root_with merged them (a running child scan then writes for a deleted root id → FK errors, not corruption) — detach first; same race in root_remove between detach_root_from_queue and remove_root; a watcher-detected missing folder shows 'Folder missing' but no prompt (and plain Remove skips the Missing re-check) — prompt and route through resolve_missing_root; **auto-rescan on drive reconnect not wired yet** (core of this ticket); root ids get reused (re-added root got id 1) — AUTOINCREMENT on roots or key UI state by something stable.
- 2026-12-17 builder (VC-20): done, status review. Reconnect: `RootOnline` -> `schedule_reconnect_rescan` waits a 5 s settle (voided by RootOffline/RootMissing or a newer RootOnline), skips if auto_rescan is off, the root is no longer available, or a re-scan was queued for it in the last 120 s (`core/rescan.rs` RescanGate; startup queueing also counts); `ScanQueue::enqueue` dedups queued/running. Startup `auto_rescan` honours the setting. Settings > Library has "Auto-rescan on start and drive connect". Sidebar flips and queue entries already follow RootOnline/Offline + ScanQueue events (no UI change needed).
- 2026-12-17 builder (VC-20) VC-09 items: decode failures of bad content are stored in new table `decode_failures` (schema v6) and excluded from `container_needs_embeddings`/`audio_missing_embeddings`, so a zip with undecodable content twice is skipped on rescan (cleared when the content is embedded); `group_unchanged` now mirrors the writer (identical content = one member, effective group type) so such groups are skipped. Both tests fail on the old code.
- 2026-12-17 builder (VC-20) VC-13b+16 items: `roots_absorbed_by` + `Core::begin_removal` guard: root_add detaches absorbed roots before the merge; root_remove/confirm hold the guard so no scan can be queued between detach and delete (`enqueue_scan` is the only enqueue path); watcher `RootMissing` now calls `note_missing_root` (prompt via awaiting_confirmation), RootOnline/Offline clear it; plain Remove of a Missing root goes through `resolve_missing_root` (re-check); roots table is AUTOINCREMENT (migration v6, ids never reused).
- 2026-12-17 builder (VC-20) skipped: VC-18 splice-strip best-tick tolerance (SpliceStrip.tsx belongs to the parallel VC-18 follow-ups).
- 2026-12-17 builder (VC-20) tests: vc-core 345 passed (4 ignored), vibecheck 55, vitest 96, other crates unchanged; fmt, clippy -D warnings, pnpm build clean. Models not touched (no VC_REQUIRE_MODELS run; scan tests use the fake embedder).
- 2026-12-17 builder (VC-20) owner manual test (USB unplug/replug, cannot be done by the agent): with a model installed and a USB library root added, run `pnpm tauri dev`. 1) Wait for the startup scan to finish. 2) Unplug the drive: within ~10 s the sidebar root shows offline, search results from it grey out. 3) Replug: it flips to online, and about 5 s later a scan of that root appears in the queue (once). 4) Unplug/replug quickly 4-5 times: still at most one scan, and none within 2 minutes of the last. 5) Turn off Settings > Library toggle, unplug/replug: no scan appears; restart the app: no startup scan. 6) Rename the root folder on the drive while connected: a "folder missing" question appears without a scan; Remove on that root asks the same question path.
- 2026-12-17 builder (VC-20) merged main (VC-21 + VC-22): VC-21 owns schema v5 (`root_index`), so this ticket's migration is now `schema_v6.sql` (decode_failures + roots AUTOINCREMENT rebuild; root_index references roots by name so it survives the rebuild, covered by the v5->v6 test). Conflicts: store/schema_v5.sql (took main), store/tests.rs, src-tauri core/scan.rs. VC-21 `check_scan_model` replaces my `preload_audio_encoder` (flag removed); the VC-20 rescan tests install a fake model (`env_scannable`). Gates: fmt, clippy -D warnings, cargo test --workspace (vc-core 362, vibecheck 74), vitest 104, pnpm build, tauri debug build all clean. bindings.ts merged cleanly and bindings_are_up_to_date passes (no regeneration needed).
- 2026-12-17 coordinator: Opus review (high) verdict merge; migration v6 tested on a 139 MB synthetic v5 library (identical tables, clean rollback). Merged. Follow-ups logged on VC-23.
