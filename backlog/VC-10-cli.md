---
id: VC-10
title: vc-cli: add-folder, scan, search, eval
status: done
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
- 2026-12-17 builder: vc-cli done. Subcommands `models path|list`, `add-folder`, `roots`, `scan`, `search`, `like <group-id>`, `errors`, `stats`, `gc-orphans`, `eval`; global `--db`, `--models-dir`; `--model` accepts a manifest id, a folder name under the models dir or a model folder path (id = folder name); `--stride/--cap`, `--device`. `scan` runs `Spool::clear_stale` before `scan_root`; `gc-orphans` calls `Store::gc_orphans`. A DB records its windowing in meta (`windowing`, e.g. `s10c24`) and refuses another stride/cap; the CLI also refuses a DB inside a library folder.
- 2026-12-17 builder: vc-core additions: `eval` module (query file parse/validate, loose pack+name matching, recall@k/MRR, `TemplateSet`, `windowing_key`; `toml` dep) and `Store::library_stats`. `eval` grid = models x stride x cap x templates (`--template` repeatable, `--raw`, `--template-music`, `--template-sfx`), one DB per windowing under `--db-dir` (or a single `--db`), scans incrementally unless `--no-scan`, one comparison table (music / sfx / all, R@k + MRR) and a per-query rank table. `eval/queries.example.toml` (fixtures) and `eval/queries.toml` (the 20 owner-approved draft queries in the final format; VC-11 may refine) added.
- 2026-12-17 builder: draft queries on a copy of VC-09's smoke.db (xenova unfused, default windowing, music template vs raw): recall@10 3/20 vs 9/20, MRR 0.090 vs 0.175 (music 2/12 vs 5/12, sfx 1/8 vs 4/8). Music template flips SFX queries to music; raw is better on both kinds on this DB. No full E:\ scan run (not needed; smoke.db reused).

- 2026-12-17 coordinator: Opus review (medium) MERGE WITH FOLLOW-UPS, metrics verified by hand. Gates re-run on merged main. Merged.
