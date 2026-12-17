---
id: VC-11
title: Eval on owner's library; model + template decision; docs/EVAL.md
status: review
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
- 2026-12-17 coordinator (VC-09 review on the E:\ smoke DB C:\Users\xbox\AppData\Local\Temp\vc09\smoke.db): **template matters a lot** — exact query: 'sword hit', 'explosion', 'footsteps on gravel' return only SFX (explosion → Pot Fire 0.74, Pot Explosion 0.70); with 'This is a piece of music that sounds like: …' every query flips to music and 'Abstract Experimental Track #1' tops everything (hub vector). Evaluate raw vs templated vs kind-specific templates (e.g. a sound-effect template for SFX) and hubness mitigation. Kind heuristic: '≥ 30 s = Music' labels short music as SFX ('Logos Pack – Action Games > Logo', 'Motivational Uplifting Indie Pop (Short2 Looped)', 'Cinematic Heroical Loops > Hope') — revisit or rely on pack overrides. Throughput: two DML sessions, static batch; decode pool can hold threads × ~46 MB while waiting for the window budget.
- 2026-12-17 coordinator: owner approved backlog/eval-queries-draft.md as-is (20 queries: 12 music, 8 SFX). Convert to eval/queries.toml in VC-10/VC-11.
- 2026-12-17 coordinator (VC-10 review — fix in VC-11 or its fix round): run check_db_outside **before** open_store in add-folder/scan/eval (today a --db inside the library leaves a file there; eval doesn't check --db-dir at all); pack matching is a substring after normalising ('Vol2' matches 'Vol20') — use word boundaries; consider an MRR@10 column in EVAL.md (current MRR is over the first 100 rows, labelled).
- 2026-12-17 builder (Opus 5.5): VC-10 review fixes: `check_db_outside` moved to `vc-cli::env` and run **before** `open_store` in add-folder and eval (`--library`; eval also re-checks every stored root before scanning); nothing is created on refusal (test); `scan` refuses a missing --db instead of creating an empty one; pack matching on whole words, letters/digits split (`Vol2` = `Vol. 2`, not `Vol20`; tests); `Metrics::mrr_at_k` + an MRR@k column per kind (fold from +0.0, no more "-0.000").
- 2026-12-17 builder: indexed all of E:\Ovani Music (20,356 locations, 8,594 embedded, 0 errors) into %TEMP%\vibecheck-eval\ with unfused s10c24, larger s10c24 and larger s5c24; evals for raw / music / "sound of" / kind-specific / 2 extra templates, with and without --kind-filter; hub counts over every query's top 10. Run was cut off by an API rate limit and resumed from the saved outputs; unfused full-scan time was not captured (not rescanned, per brief).
- 2026-12-17 builder: docs/EVAL.md written. Recommendation: ship **Xenova unfused**, **raw query by default** (the PLAN §4 music template is the worst setting for unfused and creates two hubs in every top 10), keep **10 s / 24** windowing. larger_clap_general + "This is a sound of {query}" ties on recall (9/20) and leads on MRR@10 (0.227 vs 0.166); not a clear win by the decision rule — owner decides. PLAN §10 left to the coordinator.
- 2026-12-17 builder: `git merge main` was a no-op (branch already at main 3b9ff97). Gates: fmt ok; clippy -D warnings ok; `VC_REQUIRE_MODELS=1 cargo test --workspace` 414 passed / 0 failed / 8 ignored (models present); pnpm build ok; pnpm test 76/76.
