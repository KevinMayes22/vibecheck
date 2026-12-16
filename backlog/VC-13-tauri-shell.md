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
  reveal in explorer, check file online.
- Events: model download progress, scan progress/state, root online/offline, library changed.
- `tauri-specta` generates `src/bindings.ts`; a CI check fails if bindings are stale.
- `settings.json` in `%APPDATA%\VibeCheck`; DB/models/logs in `%LOCALAPPDATA%\VibeCheck`; `tracing` + rolling file appender (5 x 10 MB).
- Asset protocol enabled with an **empty static scope**; roots are allowed dynamically at runtime (and on add/absorb), removed on root removal.
- Plugins: dialog, opener; drag-out plugin (`tauri-plugin-drag` or equivalent) wired for VC-18. Capabilities minimal.

## Acceptance
- Rust tests for command handlers where practical; `pnpm build` uses generated bindings; app starts with no model and
  reports Missing status; logs written.

## Log
- 2026-12-16 created.
