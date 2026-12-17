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
- On play: backend "prepare audio" picks the best location (loose > zip > nested, online first). If none is online,
  toast "Connect {volume label} to play". Zip entries are extracted to the cache first (< 1 s); nested-zip entries show
  a **"Preparing pack..." progress state** on the first play from that pack (~10 s), instant afterwards.
- Drag-out and Reveal use the prepared real file; **Extract to...** saves a permanent copy (folder picker).
- Plays the row's representative (Main for songs, best take for take groups) unless a specific version/take was chosen.
- Starts at the best matching window (`start_sec`), with a "from start" control.
- Play/pause, prev/next result, seek scrubber, current/total time, volume (persisted), star, Reveal in Explorer,
  native drag-out of the file (drag handle) to DAW/NLE.
- Global shortcuts inside the window: Space play/pause, Left/Right seek, N/P next/prev.

## Acceptance
- Manual checks recorded in the Log: WAV/MP3/FLAC/OGG/M4A seek works; drag into a DAW or Explorer copies the file;
  offline toast; a track from a flat zip and one from a nested zip on `E:\Ovani Music` play, drag and reveal. Component tests for state logic display.

## Log
- 2026-12-16 created.
- 2026-12-16 coordinator: owner approved VC-14 direction. Build the player timeline as the **splice strip** in docs/design/DESIGN.md, fed by VC-08's per-window scores for the playing track. Below 1024 px the results table drops Rank/Kind/Best (owner approved).
- 2026-12-16 coordinator (VC-14 review M1/L4): splice strip segments are positioned and sized by start_sec/len_sec over the track duration (gaps or stretched segments when the 24-cap applies; single segment for short clips), not equal-width flex — update docs/design/DESIGN.md:332-339 accordingly. Add 'Extract to…' and 'from start' to the player bar spec incl. < 1024 px behaviour.
- 2026-12-16 coordinator (VC-25 review): always pass with_expected(size, crc32) so cache hits never touch the zip (work offline) and changed zips report Changed; ExtractCache::get blocks (seconds when preparing a pack) — run off the UI thread; map PreparingPack → 'Preparing pack…'. A returned cached file can later be evicted (no lease) — add a pin/lease guard for the playing file, and use extract_to for drag-out so the DAW gets a stable copy. Nested plays currently always open the outer zip even when the inner pack is cached (offline drive ⇒ play fails) — consider storing the inner zip identity.
- 2026-12-17 coordinator (VC-08 review): window_scores(playing_audio, results.query, results.scale) returns None for a version → show the Main's strip or hide it; flat scale falls back to the track's own range (fix round).
- 2026-12-17 coordinator (VC-13a review): extract_audio_to must also refuse %LOCALAPPDATA%\VibeCheck (esp. extracted\ — eviction / tmp wipe would delete the copy); note drag:default lets the webview start a drag of any path — keep drag sources backend-resolved.
- 2026-12-17 coordinator (VC-15 review): add consent-lock tests — modelDownload not called on boot; saving a token in Settings without a pending refusal starts no download.
- 2026-12-17 coordinator (VC-17 review): intents come from useSearchStore.intent {seq, action play|pause|reveal|drag, audioId, groupId, startSec}; add **searchId** to the intent (window_scores needs the search the track was played from; re-runs replace response.search_id). Main rows have no drag grip — decide drag-out on main rows. onDragStart preventDefaults and only emits an intent → start the native drag from pointer-down. Drive-check failures other than offline currently toast 'Connect the drive' (search-store.ts:137) — show the real error. Queue for prev/next = response.rows + activeIndex; Toaster is global (useToastStore.getState().show).
