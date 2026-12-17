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
- 2026-12-16 coordinator (VC-14 review): first UI ticket also does: L1 src/App.tsx uses removed Tailwind classes (text-violet-400 etc.) — switch to theme tokens and add a CI/test grep that rejects default palette/text-size classes; L2 src/index.css `@import "tailwindcss" source(none);` + `@source "../src"; @source "../index.html";` so docs/backlog don't generate utilities; L3 add `*.woff2 binary` / `*.woff binary` to .gitattributes; L5 record Archivo release/subset source next to OFL.txt; L6 DESIGN.md: name the breakpoint (Tailwind default lg = 64rem; narrow-first, lg: for wide).
- 2026-12-17 coordinator (VC-12 review): show Verifying as 'checking…'; bytes_to_download excludes Verifying files; token_sent distinguishes 'Enter token' from 'token rejected'. Live HF download verified 2026-12-17 (592.4 MiB, CDN us.aws.cdn.hf.co).
