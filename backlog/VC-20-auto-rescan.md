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
