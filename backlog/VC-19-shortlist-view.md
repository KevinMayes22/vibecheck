---
id: VC-19
title: Shortlist view
status: done
milestone: M3
model: claude-haiku-5-5
effort: medium
depends-on: [VC-18]
branch: agent/vc-19-shortlist-view
---

## Goal
See and audition starred tracks.

## Scope
- Sidebar entry "Shortlist (N)"; view lists starred tracks (newest first) using the same row component as results
  (no match pill); unstar; play; reveal; drag-out; offline greyed.
- Backend commands already exist (VC-13); add none unless missing (then stop and report).

## Acceptance
- Component test: star from results appears in shortlist; unstar removes it.

## Log
- 2026-12-16 created.
- 2026-12-17 coordinator (VC-18 review): AIFF can't play in WebView2 — transcode to WAV in prepare_audio (backend) so AIFF tracks play/drag; add a backend cancel for 'Preparing pack' (stop the wasted copy); prune old dragout\ copies (LRU or on startup); optionally store inner-zip identity so cached nested plays work offline.
- 2026-12-17 coordinator: the VC-18 review backend follow-ups logged above (AIFF transcode, Preparing-pack cancel, dragout pruning, inner-zip identity) moved to a separate task (branch agent/vc-18-followups); VC-19 is the shortlist view only.
- 2026-12-17 builder (VC-19): shortlist view built. Sidebar entry "Shortlist (N)" (Shell.tsx); `Shortlist` screen (`src/screens/Shortlist.tsx`) renders `ShortlistTable` in `search/ResultsTable.tsx`, the results `ResultRow` with a `shortlist` variant (no rank, no match pill, no "More like this"). Shortlist state, refresh and `rowForGroup` live in `search-store.ts`; star/unstar refresh the list; the player's star and play-from-shortlist use `rowForGroup`. No backend commands added.
- 2026-12-17 builder: gap, not blocking: `shortlist_list` returns no members, rank, match or best window. Shortlisted rows have no "+N versions" expander and play from the start (not the best window). Backend could add `members` and `best_start_sec` to `ShortlistEntryDto` later.
- 2026-12-17 builder: known limit: prev / next in the player still walk the current search results only, so from the shortlist they do nothing useful until a search is run.
- 2026-12-17 builder tests: `pnpm test` 78 passed (6 files), of which `src/shortlist.test.tsx` 2 passed (star from results appears in the shortlist newest first, unstar removes it and syncs back to results; play, reveal and offline greyed from the shortlist). `pnpm build` (tsc + vite) passed. Rust gates: see the gate lines below.
- 2026-12-17 builder (VC-19 fix round 1): merged main (Shell imports take main + Star; search-store drops driveLabels/fetchDriveLabel, keeps shortlist). Added `volume_label` to `ShortlistEntryDto` (filled in core/library.rs `shortlist_list` like search rows), bindings regenerated, mapped in `shortlistRow`; offline shortlist rows show the drive name. Tests: core stars_and_shortlist test + shortlist.test.tsx. Gates green (fmt, clippy, cargo test, pnpm build, pnpm test 98, tauri debug build). Status stays review.
- 2026-12-17 coordinator: Opus review (medium) CHANGES REQUIRED (merge conflicts only) → resolved ca0330b + volume_label on ShortlistEntryDto. Gates re-run on merged main (pnpm 98). Merged.
