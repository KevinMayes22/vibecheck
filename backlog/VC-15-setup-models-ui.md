---
id: VC-15
title: Setup screen + Models panel UI
status: todo
milestone: M2
model: claude-sonnet-5-5
effort: medium
depends-on: [VC-13, VC-14]
branch: agent/vc-15-setup-models-ui
---

## Goal
First run asks permission, downloads, verifies; the same panel lives in Settings.

## Scope
- Full-screen Setup when any required model file is not Ready: list parts with size + status, device badge,
  "Download missing models (~N MB)" button, per-file and overall progress, cancel, "Corrupt - click to re-download",
  "Import from file...", terms/token prompt (Open model page / Enter token) on `NeedsTermsOrToken`.
- Later-missing banner "Missing {model} - click here to download"; search/scan controls disabled with tooltip.
- Settings -> Models panel: same component + device override + storage path + HF token set/clear.
- Render-only: all state comes from backend events/commands.

## Acceptance
- Vitest component tests with mocked bindings; manual run on a clean `%LOCALAPPDATA%` succeeds end to end.

## Log
- 2026-12-16 created.
