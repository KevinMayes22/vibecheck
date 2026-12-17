---
id: VC-16
title: Library sidebar UI: folders, scan progress, offline, scan errors
status: done
milestone: M3
model: claude-sonnet-5-5
effort: medium
depends-on: [VC-15]
branch: agent/vc-16-library-sidebar-ui
---

## Goal
Manage library roots and watch scans.

## Scope
- Add Music Folder (native dialog), root list with track counts, offline indicator + volume label, Re-scan / Remove (confirm).
- Nesting messages from backend shown inline. Root-missing confirmation dialog (prune or keep).
- Live progress bar, current file, processed/total/skipped/errors, queued scans, Cancel.
- Scan errors panel (file, error, time).

## Acceptance
- Component tests with mocked events; manual run against fixtures.

## Log
- 2026-12-16 created.
- 2026-12-17 coordinator (VC-13a review): look-alike-drive prompts at startup are only logged and the watcher's first poll is silent → prompt from roots_list entries with state "unconfirmed" (they carry rebind), not only from root-unconfirmed events.
- 2026-12-17 coordinator (VC-15): the Setup Ready screen's single 'Continue' becomes the add-library-folder step; replace the Workspace placeholder in src/screens/Shell.tsx and keep <ModelBanner/>; view routing via useAppStore().view / goto(); conventions: theme tokens only (design-tokens.test.ts), components in src/components, shared classes in src/ui.ts, tests mock ./bindings via src/test-bindings.ts + src/test-fixtures.ts.
- 2026-12-17 coordinator (VC-09 review): files_found grows as zips are opened — base the progress bar on zips_done/zips_found plus files, not a fixed total.
- 2026-12-17 coordinator (VC-17 review, backend): put volume_label on ResultRowDto (rows and members) — today each offline row calls check_location_online (refresh_roots + volume scan each), up to 100 parallel calls per search; expose each member's role (version / loop_of_main) in the DTO instead of the TS regex /^cut\b/i (ResultsTable.tsx:41). Do these in VC-13b or VC-16 (backend DTO change + regenerate bindings).
- 2026-12-17 builder (VC-16, combined with VC-13b): `src/library-store.ts` (Zustand mirror: roots, queue, last results, per-root error counts, notices, prompts) + `src/library/` (`LibrarySection`, `ScanPanel`, `ScanErrorsDrawer`, `Prompts`) + `components/Dialog.tsx`; `Shell` shows the Library section (Add Music Folder via the backend picker, roots with counts, Offline tag + `Connect {volume label}`, Unconfirmed tag, hover/focus Re-scan and Remove-with-confirm, `done / found` and a 2 px amber bar while scanning, `queued`), the live Scan panel (percent from the backend, Indexed / Checked / Unchanged, skipped / Already indexed elsewhere / Errors / Zips, current file, `Queued next`, Stop after current file) and the Scan errors entry + 540 px drawer (root picker, Copy path, Re-scan, Copy list). At the 56 px rail only an Add folder button and an amber spinner show. Prompts: look-alike drive (driven by `roots_list` state `unconfirmed` AND by the add flow's `rebind_proposed`; Yes -> `rebind_confirm`, No -> add as new volume, or Not now for a stored root which then shows an Unconfirmed tag you can reopen), missing folder (from the queue's `awaiting_confirmation`: Remove -> `root_confirm_missing`, Keep -> `root_keep_missing`), remove root. Backend messages (covered, merged N folders, not scanned yet, scan failed, `no_model`) appear inline. Progress is never based on a fixed total (backend `percent` from files + zips).
- 2026-12-17 builder (VC-16): Setup's Ready screen: `Continue` became `Add music folder...` (adds, then opens the workspace; stays on cancel / look-alike question) plus `Skip for now` / `Continue` once a root exists. Search: rows and members use the backend's `volume_label` and `role` (the `/^cut\b/i` regex and the per-row `check_location_online` are gone; the driveLabels state was removed; the play click still checks the one audio so a reconnected drive plays). `test-bindings` listeners are now a Set per event (several listeners per event). Tests (`pnpm test` 63 before the VC-18 merge, all green after): sidebar list/offline/counts, re-scan, remove confirm/cancel, add (merged note, covered refusal, not-scanned note, look-alike add and startup unconfirmed prompt), live progress from events + cancel, indeterminate listing phase, finished/failed refresh, `no_model` message, missing-folder remove/keep, scan errors drawer, Setup add-folder step. Screenshots of the real app: see the VC-13b+16 final report.
- 2026-12-17 coordinator: VC-13b+16 Opus review CHANGES REQUIRED (pnpm build broken by a test fixture missing role) → fixed d42105b; real-app scan of E:\Ovani Music verified by reviewer (≈10 min, 20,356 tracks, 0 errors). Gates re-run on merged main (vc-core 339, vibecheck 43; pnpm 94). Merged.
