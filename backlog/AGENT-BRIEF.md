# Brief for every builder agent

You are building one ticket of VibeCheck. Read `docs/PLAN.md`, `backlog/README.md` and your ticket first.
The decisions in `docs/PLAN.md` are settled; if your ticket seems to need a different decision, stop and report it.

## Workflow
1. Repo: `D:\src\Vibecheck` (git, branch `main`). Do NOT work in the main checkout. Create your own worktree:
   `git -C "D:\src\Vibecheck" worktree add "D:\src\Vibecheck\.worktrees\<ticket>" -b <branch from the ticket> main`
   and work only there. Other agents work in parallel in their own worktrees.
2. Build only your ticket's scope. If you need a change owned by another ticket, note it in your Log and stop at the boundary.
3. Quality gates before you finish: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`, and once the frontend exists `pnpm build` and `pnpm test`.
   Model tests skip (print `SKIP`) only when the models directory (`VC_MODELS_DIR`, else `<main checkout>/models`) is
   absent or empty; a non-empty but incomplete models directory fails them with the list of missing files. Any ticket
   that touches `vc-core::model`, `audio` decode/resample or the parity fixtures must also run
   `VC_REQUIRE_MODELS=1 cargo test -p vc-core` and report that count, and say in its Log if models were not available.
4. Commit on your branch with clear messages ending with the trailer your harness gives you
   (`Co-Authored-By: Claude <your model> <noreply@anthropic.com>`). Commit the ticket file too: set `status: review` and
   append dated Log lines (what you did, tests run with counts, anything skipped and why).
5. Before your final report run `git merge main` in your worktree, resolve conflicts keeping BOTH sides' intent, commit,
   and re-run all gates on the merged tree.
6. Do NOT merge to `main`, do NOT push, do NOT delete your worktree. The coordinator reviews and merges.
7. Final report (all the coordinator sees): branch, head commit, files/crates touched, gate results with counts,
   deviations from the ticket, open problems. Be honest about anything not verified.

## Rules that apply to all code
- **Backend holds all logic.** React only renders state and sends intents via generated Tauri bindings. No ranking,
  filtering, path handling or business rules in TypeScript.
- `vc-core` has no Tauri dependency; it is shared by the app and `vc-cli`.
- No network calls except model downloads from manifest URLs after explicit user consent. No telemetry.
- Never log or persist the HF token outside Credential Manager. Never log full audio file contents.
- Never delete DB rows for tracks on an offline volume or a vanished root (see PLAN §4 pruning).
- No `unwrap()`/`expect()` on file, decode or user input paths; corrupt audio must become a recorded scan error.
- No `dangerouslySetInnerHTML`. Prefer small, tested functions.
- Machine: Windows 11, RTX 5070 Laptop (8 GB), Rust 1.97, Node 24, Python 3.10. `uv` is not installed (install it if your
  ticket needs it). The audio library is on the owner's drives — never write to library folders.
