---
id: VC-23
title: Polish pass (impeccable): empty/error states, keyboard, accessibility
status: todo
milestone: M4
model: claude-sonnet-5-5
effort: high
depends-on: [VC-19, VC-20]
branch: agent/vc-23-polish-pass
---

## Goal
Make it feel finished.

## Scope
- Use the **impeccable** skill against `docs/design/DESIGN.md`.
- Empty states (no roots, no results, empty shortlist), error states (scan errors, download failures, DirectML fallback notice),
  loading states, focus rings, keyboard navigation, contrast, reduced motion.

## Acceptance
- Finish-review notes in the Log; no regressions in gates.

## Log
- 2026-12-16 created.
- 2026-12-17 coordinator (VC-13a review): if Core::new fails (DB locked/corrupt) the app logs and exits with no dialog — show an error dialog; a second instance logs 'starting' and rotates the shared log before exiting — init single-instance before logging. extract_audio_to destination guard (see VC-18).
- 2026-12-17 coordinator (VC-15 review): Settings 'Save token' retries a refused download — label it 'Save and retry' while a refusal is pending; download() always switches to Setup — only the banner should; validate manifest model_page_url is https huggingface.co; Corrupt rows lack the mock's static reason; device badge text simplified — revisit.
- 2026-12-17 coordinator (VC-17 review a11y): role=gridcell in the grid; roving tabindex for row buttons; Vibe Match cosine tooltip keyboard-reachable (aria-describedby); pack-kind menu focus + arrow keys; keep the keyboard cursor on the same group_id across quiet re-runs; Enter with empty query after More-like-this must clear results / bump requestSeq.
- 2026-12-17 coordinator (VC-10 review): an eval DB reused with a different --library keeps old roots and searches them — print roots in the eval header or limit search to the eval's root.
- 2026-12-17 coordinator (VC-18 review, backend-only tidy): move bestStartSec() (src/player-store.ts:59-64) and the ±1.5 s version-borrow decision (PlayerBar.tsx:150) into the backend — window_scores should return the strip to show for a given audio with a 'borrowed from Main' flag. **Owner manual checks before release:** real OS drag into a DAW and Explorer; flat-zip and nested-zip tracks from E:\Ovani Music: play, drag, reveal; real offline toast; real splice-strip scores from a live search.
- 2026-12-17 coordinator (VC-13b+16 review): result rows don't refresh during a scan (only on re-search); scan mock items missing: 'Indexing… results cover N' banner, Speed line, drive label in the scanning meta line; error notices persist after a later success on the same root; player keeps showing a track from a removed root; refresh() fetches the full scan-error list per root just to count — add a backend count; sidebar 'N files skipped' for errors reads like 'Unchanged, skipped' — relabel. Real-library screenshot 2026-12-17 showed apparent duplicate rows ('Only Forward', 'Dreams of Glory' ×2, non-Ovani Game Music packs) — check whether they are distinct files (different CRC) or a dedupe/grouping bug.
- 2026-12-17 coordinator (VC-19 review): shortlist rows can't expand '+N versions' and play from 0:00 (ShortlistEntryDto has no members / best start) — add them; player prev/next walk only search results (make them walk the shortlist when playing from it); ShortlistTable has no arrow/Enter navigation; App.tsx fetches the shortlist at startup even on Setup — fetch on entering the workspace; add a drag-out test from a shortlist row.
