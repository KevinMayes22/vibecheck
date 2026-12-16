# VibeCheck

Local AI semantic search/audition tool for royalty-free music libraries. Tauri v2 + Rust engine, React UI.
Read `docs/PLAN.md` (settled decisions), `backlog/AGENT-BRIEF.md` (builder workflow and rules) and `backlog/README.md`.

## Layout
- `crates/vc-core` — engine library, **no Tauri dependency**, shared by app and CLI.
- `crates/vc-cli` — dev harness (scan, search, eval).
- `src-tauri` — Tauri app shell (commands, events, settings, plugins). Crate `vibecheck`, lib `vibecheck_lib`.
- `src/` — React + TS (strict) + Vite + Tailwind + Zustand + Lucide; tests with Vitest.
- `docs/`, `backlog/` — plan and tickets (coordinator owns `backlog/`).

## Backend-only rule
All logic (ranking, filtering, path handling, business rules) lives in Rust. React only renders state and sends intents
via Tauri commands. No `dangerouslySetInnerHTML`.

## Gates (run before finishing any ticket)
```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pnpm build
pnpm test
```
Run the app: `pnpm tauri dev`. Debug compile check: `pnpm tauri build --debug --no-bundle`.

## Conventions
- Windows 11 primary; package manager is pnpm; Rust toolchain pinned to stable in `rust-toolchain.toml`.
- No `unwrap()`/`expect()` on file, decode or user-input paths. No network except consented model downloads. No telemetry.
