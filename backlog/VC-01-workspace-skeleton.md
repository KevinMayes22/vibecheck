---
id: VC-01
title: Workspace skeleton: cargo workspace, Tauri v2 + React/TS/Vite/Tailwind, CI
status: review
milestone: M0
model: claude-sonnet-5-5
effort: medium
depends-on: []
branch: agent/vc-01-workspace-skeleton
---

## Goal
An empty but buildable repo every other ticket can land in.

## Scope
- Cargo workspace: `crates/vc-core` (lib, no Tauri dep), `crates/vc-cli` (bin), `src-tauri` (Tauri v2 app).
- Frontend at repo root `src/`: React 18+, TypeScript strict, Vite, Tailwind, Lucide, Zustand, Vitest; pnpm.
- Tauri v2 app opens a window titled "VibeCheck"; identifier `uk.co.kmayes.vibecheck`; product name `VibeCheck`.
- `.gitignore` (target, node_modules, `.worktrees/`, `tools/.venv`, `*.onnx`, local model dirs).
- `rust-toolchain.toml` pinned to stable; `rustfmt.toml`; clippy config.
- GitHub Actions on `windows-latest`: fmt check, clippy -D warnings, cargo test, pnpm build, pnpm test.
- Root `CLAUDE.md` summarising gates, layout and the backend-only rule (point at PLAN and AGENT-BRIEF).

## Acceptance
- `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `pnpm build`, `pnpm test` green locally.
- `pnpm tauri dev` opens the window.

## Log
- 2026-12-16 created.
- 2026-12-16 built on agent/vc-01-workspace-skeleton: cargo workspace (vc-core, vc-cli, src-tauri crate `vibecheck`), Tauri 2.13 + React 19/TS strict/Vite 8/Tailwind 4/Zustand/Lucide/Vitest 5 with pnpm 11, CI, rust-toolchain/rustfmt/clippy config, CLAUDE.md, placeholder icons (generated; VC-22 replaces).
- 2026-12-16 gates: cargo fmt OK; clippy -D warnings OK; cargo test 2 passed (vc-core); pnpm build OK; pnpm test 1 passed; `pnpm tauri build --debug --no-bundle` OK; launched vibecheck.exe, window title "VibeCheck", then closed it. `pnpm tauri dev` not run separately (same binary, devUrl 1420 configured).
