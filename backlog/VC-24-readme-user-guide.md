---
id: VC-24
title: README + user guide
status: done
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
- 2026-12-17 builder (Haiku 5.5): done, ready for review. Branch `agent/vc-24-readme-user-guide`. Docs only: `README.md` (new; owner's tagline, The Problem and The Solution kept as written; How It Works, Tech Stack, Performance, Getting Started (users + developers), Licence, Disclaimer corrected to the real project) and `docs/USER-GUIDE.md` (new: install with SmartScreen, first-run model download, folders, external drives, search, results/versions/takes/packs, player and drag-out, shortlist, settings, data and privacy, logs, upgrades, uninstall, troubleshooting). Every claim checked against PLAN, EVAL, the ticket logs and the code (paths.rs, settings.rs, logging.rs, manifest.json, scan/plan, store, installer.nsi, commands.rs).
  - Found while checking, **not fixed here (product code)**: the NSIS "Delete app data" checkbox removes `%APPDATA%\uk.co.kmayes.vibecheck` and `%LOCALAPPDATA%\uk.co.kmayes.vibecheck` (`$BUNDLEID` = the identifier), not `%LOCALAPPDATA%\VibeCheck` or `%APPDATA%\VibeCheck`. The guide tells users to delete those by hand and flags the checkbox as a known issue. Fix in installer.nsi (VC-22 follow-up) and then drop the known-issue note.
  - Not built yet (VC-20): automatic rescan on start / drive reconnect. The guide says so under "Not in this build yet".
  - Settings has no UI for `extract_cache_limit_mb` (settings.json only); the guide says so.
  - Unverified here: the **Releases** link is relative (`../../releases`) since none is published; the shipped model's licence (VC-03 recorded Apache-2.0 only for larger_clap_general), so the README does not state it; "concrete descriptions work best" is not measured in EVAL (EVAL tested plain vs templated), so the README states plain wording only; drag-out and Reveal were not exercised by the VC-22 smoke test; the SmartScreen wording is from Windows, not from a test on a fresh machine.
  - Gates (docs only, no Rust or UI change): `cargo fmt --all --check` ok; `pnpm install --frozen-lockfile` ok; `pnpm build` ok; `pnpm test` 103 passed (8 files). Clippy and cargo test not re-run (no Rust change). Not merged, not pushed.
- 2026-12-17 builder (Haiku 5.5), review fix round 1: applied the reviewer's must-fix and follow-up items. README: owner's sentence restored verbatim at The Solution (dropped the model-download sentence), window count (up to 24) corrected, external drives mention automatic rescan on reconnect, Releases link pointed at `https://github.com/KevinMayes22/vibecheck/releases`, windowing meta-key note added under Develop it. USER-GUIDE: Releases link; "Audio preprocessor settings" label; download size ≈ 621 MB (manifest sizes sum to 621,151,500 bytes); Settings → Models buttons; sidebar icon button "Add Music Folder"; reconnect/start auto-rescan documented (VC-20 branch: `auto_rescan` setting, 5 s settle, 120 s cooldown, Settings → Library toggle) and removed from "Not in this build yet"; Settings list rewritten to the real captions (Inference, Search, Library, Models, Hugging Face, About) and the non-existent "Open logs folder" button removed; logs path given as text; pack-kind override via the pack half of the badge (ResultsTable.tsx); "Best" button (PlayerBar.tsx); Automatic device labels and "Active:" line (Settings.tsx Inference); upgrade re-check wording (VC-21); `%APPDATA%\uk.co.kmayes.vibecheck` added to the manual delete list; drag-out troubleshooting wording.
  - Verified against: `agent/vc-20-auto-rescan` (f73bd6f) for the rescan claims, since VC-20 is not on main yet. Not verified on a fresh machine: SmartScreen wording, drag-out, model-download size on the user's network.
  - Still open (product code, not this ticket): NSIS "Delete app data" removes only the `uk.co.kmayes.vibecheck` folders (VC-22 follow-up); the known-issue note stays until that is fixed.
- 2026-12-17 coordinator: one Opus review (medium), fix round 1 verified (owner sections verbatim, labels, Releases link). Merged after VC-20.
