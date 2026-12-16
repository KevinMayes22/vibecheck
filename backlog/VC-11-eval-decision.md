---
id: VC-11
title: Eval on owner's library; model + template decision; docs/EVAL.md
status: todo
milestone: M1
model: claude-opus-5-5
effort: medium
depends-on: [VC-10]
branch: agent/vc-11-eval-decision
---

## Goal
Choose the shipped model, query template and windowing with evidence.

## Scope
- **Coordinator first asks the owner** for their library path and ~15 curated query -> expected-track pairs (`eval/queries.toml`).
- Index a representative subset (or all) with both models; run evals across 3-4 templates (incl. raw) and stride/cap variants.
- Record index throughput (files/min from the external drive, windows/s), DB size, RAM.
- `docs/EVAL.md`: results tables, recommendation. Decision rule: ship `larger_clap_music` only if it clearly beats unfused
  (owner confirms); otherwise ship Xenova unfused.
- If `larger_clap_music` wins: note the follow-up to create the public `KevinMayes22/vibecheck-models` repo (owner approval
  required before creating it) and attach the ONNX files to a release.

## Acceptance
- EVAL.md committed with numbers and a clear recommendation; owner's decision recorded in PLAN section 10.

## Log
- 2026-12-16 created.
