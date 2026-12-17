---
id: VC-13
title: Tauri shell: state, commands/events (tauri-specta), settings, logs, asset scope, plugins
status: todo
milestone: M2
model: claude-sonnet-5-5
effort: high
depends-on: [VC-09, VC-12]
branch: agent/vc-13-tauri-shell
---

## Goal
Wire the engine into the app with typed commands/events; frontend gets a generated client.

## Scope
- App state owning store, search, scan queue, volume watcher, model manager.
- Commands: model status/download/cancel/import/token set-clear, device get/set, roots list/add/remove/rescan, scan cancel,
  confirm-root-missing, search, like, star/unstar, shortlist list, scan errors list, settings get/set, open logs folder,
  pack kind override, **prepare audio for play** (returns a real file path: the loose file, or an extract-cache path via
  VC-25), reveal in explorer, extract to..., extract cache size/clear, check location online.
- Events: model download progress, scan progress/state, root online/offline, library changed, **prepare-pack progress**.
- `tauri-specta` generates `src/bindings.ts`; a CI check fails if bindings are stale.
- `settings.json` in `%APPDATA%\VibeCheck`; DB/models/logs in `%LOCALAPPDATA%\VibeCheck`; `tracing` + rolling file appender (5 x 10 MB).
- Asset protocol enabled with an **empty static scope**; roots and the `extracted\` cache dir are allowed dynamically at
  runtime (roots on add/absorb, removed on root removal).
- **CSP** in `tauri.conf.json` (currently null): `default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline';
  img-src 'self' asset: http://asset.localhost data:; media-src 'self' asset: http://asset.localhost;
  connect-src ipc: http://ipc.localhost` — no network from the webview. Add the bindings-staleness check to `.github/workflows/ci.yml`.
- Plugins: dialog, opener; drag-out plugin (`tauri-plugin-drag` or equivalent) wired for VC-18. Capabilities minimal.

## Acceptance
- Rust tests for command handlers where practical; `pnpm build` uses generated bindings; app starts with no model and
  reports Missing status; logs written.

## Log
- 2026-12-16 created.
- 2026-12-16 coordinator (VC-14 review): CSP must allow `font-src 'self'` (Archivo woff2 served as assets). Third-party notices in the installer must include the Archivo OFL (src/styles/fonts/OFL.txt).
- 2026-12-16 coordinator (VC-07): startup = refresh_volumes (collect .proposed) → root_statuses for initial state (watcher's first poll is a silent baseline) → RootWatcher::spawn(Arc::new(SystemVolumes), || RootsSnapshot::load(..), DEFAULT_POLL_INTERVAL); on each RootOnline call refresh_volumes again. RootOffline is debounced (2 polls). Rebind proposals (RootUnconfirmed event / VolumeRefresh::proposed / RootAdded::RebindProposed) need a user prompt 'Is {label} at {base_path} the same disk as before?' → yes: confirm_rebind(volume_id, key) (+ re-run add_root if from an add); no during add: add_root_with(.., SerialMatch::NewVolume); otherwise leave Unconfirmed (readable, never pruned). Blocking calls (root_statuses, refresh_volumes, resolve, share()) must run off the UI/command thread; RootWatcher stop waits ≤ 2 s then detaches.
- 2026-12-16 coordinator (VC-25 review): one archive::ExtractCache per process in an Arc at default_extract_dir() — never a user-chosen folder (open() wipes <dir>/tmp; eviction deletes files under audio/ and packs/). If the location ever becomes configurable add an ownership marker file and refuse foreign folders. set_limit from settings (default 10 GB).
- 2026-12-17 coordinator (VC-12 review): all models calls block → spawn_blocking; cancel = CancelToken::cancel() on a clone; ModelStatus/Progress are serde but not specta, ModelsError not Serialize → DTOs that keep NeedsTermsOrToken { model_page_url, token_sent }; at startup run verify(id, false, …) in the background so unhashed files leave Verifying; enable single-instance (tauri-plugin-single-instance) so two app processes never share models/ .part files.
- 2026-12-17 coordinator (VC-08 review): SearchIndex behind an RwLock; load takes 2–4 s and ~1.2 GB → load in background with an 'index loading' state; debounce/cancel superseded queries; pass online_roots from vc-core::volumes; keep SearchResults.query + scale with the results for window_scores; one warm-up query after load (cold first query ~180 ms).
