---
id: VC-22
title: Installer: NSIS per-user, icons, versioning, release smoke test
status: done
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
- 2026-12-17 builder (Sonnet 5.5): done, ready for review. Branch `agent/vc-22-installer`.
  - Config: `tauri.conf.json` bundle = NSIS only, `installMode: currentUser`, WebView2 `downloadBootstrapper` (silent), English only; icons regenerated with `pnpm tauri icon` from a new 1024 px source (`src-tauri/app-icon.png`: tape-reel mark in bone on oxide-900, hub in the `mark` yellow; android/ios outputs deleted). Version comes from the Cargo workspace (0.1.0; package.json also 0.1.0). Bundled files are NOT in the base config (tauri-build fails when a listed resource is missing, which would break dev and clippy): `src-tauri/tauri.release.conf.json` adds `resources: {"release-stage/*": "./"}` and `scripts/release.ps1` fills the git-ignored `src-tauri/release-stage/` (DirectML.dll 1.15.4 from `target/release` (ort copy-dylibs), msvcp140, msvcp140_1, vcruntime140, vcruntime140_1 from the VS redist `Microsoft.VC14*.CRT` dir, generated `THIRD-PARTY-NOTICES.txt`). They install next to vibecheck.exe.
  - `/DELAYLOAD:DirectML.dll` (+ delayimp.lib) via `src-tauri/build.rs` (msvc, bins only). Delay load alone raises a loader exception if the DLL is missing, so `vc-core::model::runtime::directml_dll_present()` (std only: exe dir, else System32) makes `directml_session` return an error first, which Auto turns into a CPU fallback with `fallback_reason`. Verified only "start without the bundled DLL" (the app then used System32's DirectML.dll; Windows 11 ships one); the CPU-fallback branch itself was not exercised because DirectML.dll exists in System32 here.
  - dumpbin /dependents of the real release vibecheck.exe: normal imports are system DLLs (kernel32, user32, shell32, ole32, d3d12, dxgi, dwmapi, dbghelp, crypt32, ws2_32, setupapi, comctl32, windowscodecs, api-ms-win-crt-*, ...) plus MSVCP140.dll and MSVCP140_1.dll (both bundled; they pull in vcruntime140/vcruntime140_1, also bundled); delay-load: directml.dll (bundled). DirectML.dll itself imports only system/api-ms DLLs. onnxruntime is statically linked (no onnxruntime.dll). `release.ps1` re-runs dumpbin on every build and fails on any non-system, non-bundled import.
  - Notices: `scripts/gen-notices.mjs` (cargo metadata, normal deps for x86_64-pc-windows-msvc: 402 crates incl. symphonia MPL-2.0, lofty, tokenizers, onig, esaxx-rs; `pnpm licenses --prod`: 8 npm packages; each with licence text, grouped by identical text) + Archivo OFL + ONNX Runtime LICENSE and ThirdPartyNotices (v1.31.0 from GitHub) + DirectML redistributable LICENSE and ThirdPartyNotices (from the Microsoft.AI.DirectML 1.15.4 nupkg); those four are committed under `docs/third-party/`. 5 crates ship no licence file (alloc-stdlib, lofty_attr, ogg_pager, selectors, webview2-com-*/-sys): the notices carry declared licence, authors and source URL instead. Output ~1.1 MB, installed as `THIRD-PARTY-NOTICES.txt`.
  - Settings -> About: version + "Third-party notices" button -> new backend command `open_notices` (`src-tauri/src/notices.rs`; opens the file beside the exe in the default app, errors in dev builds where it is absent). Version injected by Vite from package.json (`__APP_VERSION__`). Bindings regenerated; one vitest + one Rust test added.
  - Gates: cargo fmt --check ok; clippy -D warnings ok; cargo test --workspace 443 passed / 8 ignored / 0 failed; pnpm build ok; pnpm test 99 passed; `scripts/release.ps1` ran all gates then the release build. The reported installer came from a `-SkipGates` rebuild after a vite.config tweak; `pnpm build`/`pnpm test` were re-run after it. `VC_REQUIRE_MODELS` run not repeated: vc-core model code only gained the DLL check in `runtime.rs`; models were present locally and the model tests ran in the workspace run.
  - Smoke test (no fresh Windows user available): silent install `VibeCheck_0.1.0_x64-setup.exe /S /D=<temp>\inst` (per-user, HKCU uninstall key, no UAC; 8 files: exe, 5 DLLs, notices, uninstall.exe), run with temp LOCALAPPDATA/APPDATA and PATH=System32;Windows only; WebView2 driven over a remote-debugging port. 1) first run: Setup showed all four parts Missing, models dir in the temp profile. 2) copied `models/xenova-clap-htsat-unfused` in, restarted: "Models ready", "Running on DirectML (GPU)", log `text encoder loaded device=DirectML (GPU)`; loaded modules msvcp140, msvcp140_1, vcruntime140, vcruntime140_1 came from the install dir. 3) `root_add` of D:\src\Vibecheck\fixtures\audio (via webview IPC; the folder picker is native): scan files=10 embedded=8 errors=2 (corrupt + empty fixtures) in 1.1 s on DirectML. 4) search "dark cinematic orchestra" ranked dark_alley first. 5) prepare_audio ok; an `<audio>` on the asset-protocol URL played ogg, mp3 and wav (currentTime advanced, muted). 6) `open_notices` opened THIRD-PARTY-NOTICES.txt in Notepad. 7) device_get: auto, active DirectML (GPU). 8) with the bundled DirectML.dll renamed the app still started and loaded System32's copy (delay-load OK). Not exercised: clicking About in the packaged UI (vitest covers it), a real Setup download, native pickers, drag-out.
  - Uninstall (`uninstall.exe /S`): removed install dir, HKCU uninstall key and shortcuts. LEFT: `%LOCALAPPDATA%\VibeCheck` (library.db + wal/shm, models\, logs\, extracted\, spool\, dragout\), `%APPDATA%\VibeCheck` (settings), the WebView2 profile `%LOCALAPPDATA%\uk.co.kmayes.vibecheck` (WebView2 ignores the LOCALAPPDATA override; it pre-existed from dev runs), and any Credential Manager token. As designed.
  - Installer binary not committed; it is unsigned (SmartScreen will warn).
- 2026-12-17 fix round 1: merged main (VC-21); store.ts conflict kept both (update actions + openNotices), bindings regenerated. Default install dir is now `%LOCALAPPDATA%\Programs\VibeCheck` via custom NSIS template `src-tauri/windows/installer.nsi` (copy of Tauri 2.13.1's template, line 332 only changed; set by `bundle.windows.nsis.template`); upgrades of existing installs keep their registered dir. release.ps1 now fails when the VC++ redist folder or dumpbin is missing and also searches Program Files (x86). Gates: fmt/clippy ok; cargo test 460 passed / 8 ignored; pnpm test 103 passed; release.ps1 ok. Install-dir behaviour verified in the rendered script only, not by a live /D-less install (see report).
- 2026-12-17 coordinator: merged into main. Removed the pre-fix test install from the owner's real %LOCALAPPDATA%\VibeCheck (program files, uninstall key, shortcuts); data kept. Follow-ups logged on VC-23/VC-24.
