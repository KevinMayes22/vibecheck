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
- Library: **`E:\Ovani Music`** (USB HDD, read-only; see PLAN section 7). Never write to `E:`.
- **Coordinator drafts** 15–20 query -> expected-song/take-group pairs from pack and track names (mix of Music and SFX,
  e.g. "spooky horror tension" -> a Horror Vol 4 song, "sword hit" -> Combos Crits and Fails takes); **the owner corrects
  them** before the eval runs. Save as `eval/queries.toml`.
- Index the whole library with both models (separate `--db` per model); run evals across 3-4 templates (incl. raw) and
  stride/cap variants. Report **Music and SFX separately** (unfused may win SFX, larger_clap_general may win music; if they
  split, report it and let the owner decide — do not invent a two-model design).
- Record index throughput (items/min from the USB HDD, windows/s, time spent spooling nested zips), dedupe savings
  (locations vs unique audio), DB size, RAM.
- `docs/EVAL.md`: results tables, recommendation. Decision rule: ship `larger_clap_general` only if it clearly beats unfused
  (owner confirms); otherwise ship Xenova unfused.
- If `larger_clap_general` wins: note the follow-up to create the public `KevinMayes22/vibecheck-models` repo (owner approval
  required before creating it) and attach the ONNX files to a release.

## Acceptance
- EVAL.md committed with numbers and a clear recommendation; owner's decision recorded in PLAN section 10.

## Log
- 2026-12-16 created.
