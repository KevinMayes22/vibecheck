---
id: VC-24
title: README + user guide
status: todo
milestone: M4
model: claude-haiku-5-5
effort: medium
depends-on: [VC-22]
branch: agent/vc-24-readme-user-guide
---

## Goal
Friends can install and use it without asking.

## Scope
- README: what it is, privacy (100% local), install (SmartScreen "More info -> Run anyway"), first run model download,
  adding folders, external drives, searching tips, shortlist, drag-out, where data lives, logs for bug reports, uninstall.
- Dev section: prerequisites, gates, layout (link PLAN/backlog).

## Acceptance
- Every claim matches current app behaviour (check against PLAN and code).

## Log
- 2026-12-16 created.
- 2026-12-17 coordinator (VC-10 review): document whether the app honours or ignores the CLI's 'windowing' meta key (a CLI scan without --db stamps it on the app DB).
- 2026-12-17 coordinator (VC-21 review): during a model swap a search can briefly return 'engine loading' (1 in 151 in the probe) — re-encode once with the new encoder on model mismatch, or document it. Mention in the user guide: first launch after an upgrade re-checks the whole library once (no re-embedding).
- 2026-12-17 coordinator (VC-22 follow-ups): document install location `%LOCALAPPDATA%\Programs\VibeCheck`, SmartScreen "More info → Run anyway", and the uninstaller's "delete app data" option (library/models in `%LOCALAPPDATA%\VibeCheck`).
