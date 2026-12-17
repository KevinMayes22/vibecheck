---
id: VC-10
title: vc-cli: add-folder, scan, search, eval
status: todo
milestone: M1
model: claude-sonnet-5-5
effort: medium
depends-on: [VC-09]
branch: agent/vc-10-cli
---

## Goal
A dev harness to exercise the engine without the UI and to run evals.

## Scope
- `vc-cli` subcommands: `models path`, `add-folder <path>`, `scan [--root]`, `search "<query>" [--raw] [--top-k] [--model]`,
  `like <track-id>`, `roots`, `errors`, `eval eval/queries.toml [--model ...] [--template ...] [--stride ... --cap ...]`.
- Uses a separate DB path flag (`--db`) so evals do not touch the app DB.
- `eval/queries.toml` format: query, kind (music|sfx), expected rows identified by pack + song/take-group name (stable
  across zip vs extracted copies), notes. Metrics: recall@10, MRR, per-query table, **split by kind**.
- `stats`: locations, unique audio, songs, versions, take groups, SFX vs Music counts, skipped/errors.
- Ships with a tiny example `eval/queries.example.toml` over fixtures.

## Acceptance
- `vc-cli eval eval/queries.example.toml` runs on fixtures and prints metrics. Help text for every subcommand.

## Log
- 2026-12-16 created.
- 2026-12-17 coordinator (VC-09 review): run archive::Spool::clear_stale when the CLI calls scan::scan_root directly; add a gc_orphans maintenance command.
