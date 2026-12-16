---
id: VC-22
title: Installer: NSIS per-user, icons, versioning, release smoke test
status: todo
milestone: M4
model: claude-sonnet-5-5
effort: medium
depends-on: [VC-19]
branch: agent/vc-22-installer
---

## Goal
An installer the owner can hand to friends.

## Scope
- Tauri bundler NSIS, `installMode: currentUser`, WebView2 download bootstrapper, app icons, version from Cargo/package.
- ONNX Runtime DirectML DLLs bundled correctly (verify `ort` load on a clean user profile).
- `scripts/release.ps1`: gates + `pnpm tauri build`, outputs installer path + SHA-256.
- Smoke test: install as a fresh Windows user, first-run Setup, download, scan fixtures, search, play, uninstall leaves
  `%LOCALAPPDATA%` data (document it).

## Acceptance
- Installer built; smoke test steps and results recorded in the Log.

## Log
- 2026-12-16 created.
- 2026-12-16 coordinator: third-party notices must list symphonia (MPL-2.0), lofty (MIT/Apache-2.0) and Archivo (OFL).
- 2026-12-16 coordinator (VC-04 review): ship DirectML.dll 1.15.4 (from target/<profile>/) next to vibecheck.exe plus app-local msvcp140.dll, msvcp140_1.dll, vcruntime140.dll, vcruntime140_1.dll (per-user installer can't run the VC++ redist). Consider /DELAYLOAD:DirectML.dll so the app starts on CPU if it is missing. Re-run dumpbin /dependents on the real vibecheck.exe. Third-party notices: ONNX Runtime ThirdPartyNotices (protobuf, abseil… statically linked), DirectML redistributable licence, tokenizers/onig/esaxx.
