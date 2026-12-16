---
id: VC-17
title: Search + results UI: chips, filters, match pill, offline rows, more-like-this
status: todo
milestone: M3
model: claude-sonnet-5-5
effort: medium
depends-on: [VC-15]
branch: agent/vc-17-search-results-ui
---

## Goal
The main search experience.

## Scope
- Large prompt input with placeholder from PLAN, preset chips (PLAN section 5), Enter to search, debounce off (explicit search).
- Filters: duration range, folder, pack; **All / Music / SFX** toggle (default All); Online-only toggle (off by default).
- Results table, one row per song / take group / single: rank, play/pause, name (+ artist/title tags), **Pack › Song**
  badge, kind, duration mm:ss, match pill (relative %, raw cosine tooltip); offline rows greyed with drive-offline icon;
  "More like this" per row; star toggle.
- Expander: songs show "+N versions" (Intensity 1/2, Cut 30/60 ...), take groups show "N takes" with the best take marked;
  each version/take is playable and draggable.
- Per-pack kind override (Music/SFX) from the pack badge's menu.
- Clicking a row plays it (via player store from VC-18 - stub the call if VC-18 has not landed).

## Acceptance
- Component tests; keyboard: up/down to move, Enter/Space to play.

## Log
- 2026-12-16 created.
