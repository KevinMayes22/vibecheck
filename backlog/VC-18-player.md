---
id: VC-18
title: Player: asset protocol, best-window seek, prev/next, reveal, drag-out, star
status: todo
milestone: M3
model: claude-sonnet-5-5
effort: high
depends-on: [VC-17]
branch: agent/vc-18-player
---

## Goal
Instant auditioning and getting the winner into a DAW.

## Scope
- Persistent bottom player using `<audio>` with `convertFileSrc` (asset protocol, Range seeking).
- On play: backend checks the file is online; if offline show toast "Connect {volume label} to play".
- Starts at the best matching window (`start_sec`), with a "from start" control.
- Play/pause, prev/next result, seek scrubber, current/total time, volume (persisted), star, Reveal in Explorer,
  native drag-out of the file (drag handle) to DAW/NLE.
- Global shortcuts inside the window: Space play/pause, Left/Right seek, N/P next/prev.

## Acceptance
- Manual checks recorded in the Log: WAV/MP3/FLAC/OGG/M4A seek works; drag into a DAW or Explorer copies the file;
  offline toast. Component tests for state logic display.

## Log
- 2026-12-16 created.
