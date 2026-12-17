---
id: VC-17
title: Search + results UI: chips, filters, match pill, offline rows, more-like-this
status: done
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
- 2026-12-17 coordinator (VC-08 review): tag text is a **filter**, a separate field from the vibe query (all words must match title/artist/album/name); there is no text-only mode yet (search needs a query vector) — show the vibe box as required or decide a browse fallback with the coordinator; 'unknown duration fails a duration bound'; match_percent = pill, cosine = tooltip; members → '+N versions/takes'; more_like_this on a version returns NoVectors → call it on the Main.
- 2026-12-17 builder: built search header (field, 5 preset chips, separate tag-text filter, All/Music/SFX, duration/pack/folder, Online only), results grid (rank, play, title, Pack › Song badge with Music/SFX override menu, kind, time, best, Vibe Match pill + cosine tooltip, "+N versions"/"N takes" expander with play/reveal/drag member rows), offline rows, more-like-this (on the row, never a version), optimistic star, keyboard (↑↓ Home End, Enter/Space play, →/← expand), empty/loading/error/no-model states. State in `src/search-store.ts`; play/reveal/drag are **intents** in that store (`intent`, `playing`) for VC-18; offline play shows toast "Connect {drive} to play" (`src/toast.ts` + `Toaster` mounted in App). No backend changes.
- Decisions: typing is explicit (Enter / chip), per the ticket; filter, kind, online-only and tag-text changes re-run an on-screen search debounced 250 ms; `library-changed` refreshes packs/roots and re-runs (500 ms debounce). Tag text alone shows a hint (no text-only mode). Offline drive name comes from `check_location_online` (rows carry no volume label). Songs list only versions in the expander (Main is the row). Below 1024 px Rank/Kind/Best and Pack/Folder/chips 4-5 hide.
- Tests: pnpm test 45 passed in 4 files (new: src/search.test.tsx, formatClock), pnpm build ok, cargo fmt/clippy clean, cargo test --workspace all pass (292 vc-core, 34 vibecheck, others), `pnpm tauri build --debug --no-bundle` ok after merging main. Real-app screenshot not taken. Visual check via headless Edge against stubbed Tauri invoke (not committed); real debug app has an empty index until VC-13b.
- 2026-12-17 coordinator: Opus review (medium) MERGE WITH FOLLOW-UPS, no blockers. Gates re-run on merged main (pnpm 45). Merged.
