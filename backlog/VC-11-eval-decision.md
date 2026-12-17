---
id: VC-11
title: Eval on owner's library; model + template decision; docs/EVAL.md
status: done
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
- 2026-12-17 builder (Opus 5.5): branch `agent/vc-11-eval` (from agent/vc-10-cli, main merged after VC-10 landed). VC-10 review fixes: `check_db_outside` moved to `vc-cli::env`, compares the DB's nearest existing ancestor (the old check passed when the DB's folder did not exist yet), and runs **before** `open_store` in add-folder and eval (against the eval library; eval also re-checks every stored root before scanning); nothing is created on refusal (test). `scan` refuses a missing --db instead of creating an empty one. Pack matching on whole words, letters/digits split (`Vol2` = `Vol. 2`, not `Vol20`; tests). `Metrics::mrr_at_k` + an MRR@k column per kind (sums fold from +0.0: an empty f64 sum printed "-0.000").
- 2026-12-17 builder: indexed all of E:\Ovani Music (20,356 locations, 8,594 embedded, 0 errors) with larger_clap_general s10c24 (924.6 s, 20.0 windows/s, peak WS 1.19 GB, 32.5 MB) and s5c24 (1,142 s) into %TEMP%ibecheck-eval; unfused = copy of the VC-09 smoke DB (not rescanned). Evals raw / t1 music / t2 "This is a sound of" / kind-specific / 2 extra templates, with and without --kind-filter; hub counts over every query's top 10.
- 2026-12-17 builder: docs/EVAL.md. Recommendation: ship **Xenova unfused**, **raw query by default** (the PLAN §4 music template is the worst setting for unfused: 3/20 vs 9/20; it puts Abstract Experimental Track #1 in 10/20 top-10s), keep **10 s / 24** windowing. larger_clap_general + "This is a sound of {query}" ties on recall (9/20) and leads on MRR@10 (0.227 vs 0.166) with disjoint hits: not a clear win by the decision rule — owner decides. Kind: 28 short music rows in 13 music packs are SFX (recommend pack-kind fallback). Found a VC-09 pipeline bug: a duplicate's pack/kind depends on scan order (3 long tracks SFX in the s5 DB). PLAN §10 left to the coordinator.
- 2026-12-17 builder: note — while this ticket ran, another session wrote a different docs/EVAL.md and Log lines into this worktree (hub counts "20/20" not supported by the saved outputs); replaced with the version above, keeping its accurate additions (kind-filter table, s5 989-vs-992 observation).
- 2026-12-17 builder: gates: fmt ok; clippy -D warnings ok; `VC_REQUIRE_MODELS=1 cargo test --workspace`: vc-cli 2 + cli 3, vc-core lib 337 (4 ignored), audio 19, model_parity 15, model_gpu 0 (3 ignored), search_fixtures 1 (1 ignored), vibecheck_lib 37; pnpm build ok; pnpm test 76 passed.
- 2026-12-17 coordinator: owner decisions recorded in PLAN §3/§4/§10 — ship Xenova unfused; raw query by default, caption template opt-in; 'Music' in any ancestor name ⇒ Music; keep s10/c24. Merged (EVAL.md + CLI fixes; coordinator-checked, no separate review: research doc + review-fix code). Implementation of the decisions: branch agent/vc-11-decisions. Open (not blocking): confirm the 6 always-missed queries by listening; explain 989 vs 992 Music rows between 5 s and 10 s DBs.
- 2026-12-17 builder (Sonnet 5.5): implemented the decisions on `agent/vc-11-decisions`. (1) Raw query by default: `Settings.exact_query` replaced by `caption_template: bool` (default off) + `query_template: String` (default `DEFAULT_QUERY_TEMPLATE`; reset if it lacks `{query}`); old settings files ignore `exact_query` (true/false/garbage all load as template off); Settings → Search section (checkbox + editable template); vc-cli search defaults to raw (`--template` opts in); `eval` with no `--template` runs raw only. (2) Kind: `grouping::kind_by_name` — SFX name > `Music` whole-word name > duration ≥ 30 s; real E:\ layout is `Game Music/<bundle>/<pack>/…`, so Logos Pack, Action Percussion Loops, Cinematic Heroical Loops and 8Bit Action Game Loops all have a `Game Music` ancestor and come out Music. Existing DBs keep their old kinds until a re-plan: VC-21's rules-version re-plan will pick this up. (3) DEFAULT_QUERY_TEMPLATE / search docs updated; scan smoke uses raw; search_fixtures still runs both variants.
- 2026-12-17 builder: gates (merged with main incl. VC-13b/16): fmt ok; clippy -D warnings ok; `VC_REQUIRE_MODELS=1 cargo test --workspace`: vc-cli 2 + 3, vc-core lib 339 (4 ignored), audio 19, model_parity 15, search_fixtures 1 (1 ignored), vibecheck_lib 45; pnpm build ok; pnpm test 95 passed; `pnpm tauri build --debug --no-bundle` ok.
- 2026-12-17 coordinator: decisions implementation 34f1db4 merged (coordinator-verified; owner decisions). Gates re-run on merged main (vibecheck 45; pnpm 95).
