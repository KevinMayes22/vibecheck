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
- 2026-12-17 coordinator (VC-21 review): update the in-memory active model inside the swap's install step (update.rs:178-186 / :37-46) — a scan starting in the gap embeds with the old model; retry deleting an old model dir at startup for any manifest model that is neither active nor target (update.rs:223-240); the first start after v5 re-plans every online root (reads every unchanged zip once) even with auto-rescan off — intended to apply the new kind rule; mention it in release notes / or follow the auto-rescan setting; guard/test that a release never drops the active model's manifest entry.
- 2026-12-17 coordinator (VC-22 review follow-ups): `directml_dll_present` should accept only the DLL next to the exe; add MIT licence text for the 5 crates missing it in THIRD-PARTY-NOTICES; state the symphonia source explicitly in notices. Installer tests must use a temp profile (a pre-fix silent install once landed in the owner's real data dir).
- 2026-12-17 coordinator (found by VC-24 builder): the uninstaller's "Delete app data" checkbox removes `%APPDATA%\uk.co.kmayes.vibecheck` and `%LOCALAPPDATA%\uk.co.kmayes.vibecheck` (`$BUNDLEID`) but not `%LOCALAPPDATA%\VibeCheck` / `%APPDATA%\VibeCheck` (library, models, logs, settings). Fix in `src-tauri/windows/installer.nsi` and update docs/USER-GUIDE.md's known-issue note.
- 2026-12-17 coordinator (VC-24 review): `open_logs_folder` exists in bindings but no screen calls it — add an "Open logs folder" button in Settings, then update docs/USER-GUIDE.md (Settings list + "Logs" section).
- 2026-12-17 coordinator (VC-20 review follow-ups):
  1. `src-tauri/src/core/update.rs:86-90` `resume_index_work` calls `queue.enqueue` directly — route through `self.enqueue_scan(*r)` so the removal guard applies (a root being removed/merged can otherwise be queued and fail on FKs).
  2. `library.rs:98` on `RootOnline`, `resume_index_work` queues immediately, bypassing the 5 s settle, 120 s cooldown and the `auto_rescan` toggle (hits every root of an upgraded pre-v5 library until its first completed scan; owner manual-test step 5 can fail). Gate it through `RescanGate`/the setting.
  3. `decode_failures` has no decoder version — clear it when the decoder version in `meta` changes (e.g. when a new format is added).
  4. Broken loose files are re-decoded every rescan (now more frequent with auto-rescan); consider skipping via `decode_failures` too.
  5. `root_add` (`library.rs:218-226`) dequeues absorbed roots before knowing the add succeeds; harmless, tidy if cheap.
  Nits: `let _ = group;` no-op in `a_decode_failure_is_remembered_…`; one >120-char comment in `schema_v6.sql`.
