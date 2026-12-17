---
id: VC-15
title: Setup screen + Models panel UI
status: done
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
- 2026-12-17 builder: built Setup (Missing/Downloading/Checking…/Ready/Corrupt per file, one Download button sized from `bytes_to_download`, per-file + overall progress with rate/ETA, Cancel, Import from file…, terms/token prompt driven by `needs_terms_or_token` incl. `token_sent`), Settings → Models (device get/set + active device, files, storage path + Open folder, HF token save/clear), workspace shell with the "Missing {model} — click here to download" banner (click downloads and shows Setup), zustand mirror (`src/store.ts`). Verifying is shown as "Checking…". Components in `src/components`, screens in `src/screens`.
- 2026-12-17 builder: VC-14 cleanups done: L1 App.tsx rewritten on theme tokens + `src/design-tokens.test.ts` greps shipped sources for default-palette/text-scale classes; L2 `index.css` uses `source(none)` + `@source "../src"`/`"../index.html"`; L3 `*.woff2`/`*.woff` binary in .gitattributes; L5 `src/styles/fonts/SOURCE.md` (upstream + hashes; the exact download URL/version was never recorded by VC-14, so it says so); L6 DESIGN.md names the `lg` (64rem) breakpoint, narrow-first.
- 2026-12-17 builder: backend change (minimal, src-tauri): commands `open_model_page(model_id)` (opens the manifest's `model_page_url` through new `Host::open_url`) and `open_models_folder`; the webview has no opener permission so "Open model page" / "Open folder" need them. Bindings regenerated; test `open_model_page_and_models_folder_ask_the_host`.
- 2026-12-17 builder: gates: fmt ok; clippy -D warnings ok; `cargo test --workspace` all pass (vibecheck 34, vc-core 292+19+15+1…); `pnpm build` ok; `pnpm test` 26 passed (format 5, design tokens 3, screens 18); `pnpm tauri build --debug --no-bundle` ok. Launched the debug exe with a clean LOCALAPPDATA: Setup renders Missing for all four files, "Download missing models (≈ 621 MB)"; screenshot docs/design/screens/setup-missing-live.png (not black). NOT done: a real download click end to end (592 MB; left for the owner's manual run) — download/progress/token flows are covered by mocked-binding tests only. VC_REQUIRE_MODELS not run (no vc-core::model change).

- 2026-12-17 coordinator: Opus review (medium) MERGE WITH FOLLOW-UPS, no blockers (consent, token, open_model_page checked). Gates re-run on merged main (292+19+15+1+34; pnpm 26). Merged.
