---
id: VC-20
title: Drive reconnect + startup auto-rescan, setting toggle
status: todo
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
