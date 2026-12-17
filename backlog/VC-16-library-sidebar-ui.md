---
id: VC-16
title: Library sidebar UI: folders, scan progress, offline, scan errors
status: todo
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
