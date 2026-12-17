---
id: VC-26
title: Post-release follow-ups from the VC-23 review
status: todo
milestone: M4
model: claude-sonnet-5-5
effort: medium
depends-on: [VC-23]
branch: agent/vc-26-followups
---

## Goal
Close the non-blocking findings from the VC-23 review (2026-12-17).

## Scope
1. **Switch now + auto-rescan off leaves offline drives un-indexed** (`src-tauri/src/core/update.rs:74-81`, `scan.rs:271,288`, `library.rs:92-97`): after `swap_active_model` clears the target and purges old vectors, a reconnecting drive is never re-indexed when auto-rescan is off, contradicting `UpdateBanner.tsx:103-104` and USER-GUIDE.md:76. Allow background work while any root's `root_index.model_id` differs from the active model (or keep a "re-index owed" meta flag). Test: switch now → reconnect with auto-rescan off → re-index runs.
2. **Config-dependent errors remembered as bad content** (`crates/vc-core/src/scan/plan.rs:42-46`, `reader.rs:362-372`): only Unsupported/Corrupt/NoAudio/Empty/UnsupportedSampleRate should go into `decode_failures`, not TooLarge/TooLong/InvalidConfig.
3. **Quiet re-run failure leaves results stuck loading** (`src/search-store.ts:224,235`): clear `loading` on a quiet failure.
4. **Uninstaller guard** (`src-tauri/windows/installer.nsi:658-683`): skip app-data deletion (or warn) when `$INSTDIR` is equal to or inside `$LOCALAPPDATA\VibeCheck`; confirm `RMDir /r` behaviour with junctions.
5. **Old-model cleanup note** (`src-tauri/src/core/update.rs:260-282`): clear the meta note when the noted model is downloaded or imported again.
6. **Backend-only rule**: move the scan tracks-per-minute average from `src/library-store.ts:94` into `ScanProgressDto`.
7. Nits: log guard dropped before the final `tracing::error!` in `src-tauri/src/lib.rs:204,235`; clamp `shortlistIndex` when the shortlist shrinks.

## Acceptance
Gates green; tests for 1, 2, 3.

## Log
- 2026-12-17 coordinator: created from the VC-23 review findings.
