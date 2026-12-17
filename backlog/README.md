# Backlog

One Markdown file per ticket: `VC-NN-slug.md`. Front matter: `status` (`todo | in-progress | review | done | blocked`),
`milestone`, `model`, `effort`, `depends-on`, `branch`. The coordinator owns this directory; builders only edit their own
ticket's `status` and append to its **Log**.

## Model allocation

Builders are delegated as Claude sub-agents (only the Claude provider is enabled in T3). Rule of thumb:

| Model | Used for |
|---|---|
| **Opus 5.5** | Highest-risk work where a subtle mistake silently ruins results: numerical parity with Python, concurrency, file-identity/pruning/archive/dedupe logic (data loss risk), ranking maths, atomic model swap, design direction, and **every pre-merge review**. |
| **Sonnet 5.5** | Standard well-specified implementation: schema, decoding, Tauri plumbing, downloader, UI screens, installer. |
| **Haiku 5.5** | Small, mechanical, low-risk tickets with tight acceptance criteria. |

Effort follows risk: `xhigh` only for the go/no-go parity ticket; `high` for tricky logic; `medium` for routine work.

**Review:** after each ticket reaches `review`, a separate **Opus 5.5 (high)** reviewer reads the diff against the ticket and
`docs/PLAN.md` before the coordinator merges. The coordinator (Opus 5.5) never writes product code.

## Tickets

| # | Title | M | Model | Effort | Depends on |
|---|---|---|---|---|---|
| VC-01 | Workspace skeleton: cargo workspace, Tauri v2 + React/TS/Vite/Tailwind, CI | M0 | Sonnet 5.5 | medium | — |
| VC-02 | CC0 fixture clips + `tools/` Python env | M0 | Sonnet 5.5 | medium | VC-01 |
| VC-03 | ONNX export (both models) + golden parity fixtures | M0 | Opus 5.5 | high | VC-02 |
| VC-04 | Rust CLAP feature extractor + `ort` inference parity (**go/no-go**) | M0 | Opus 5.5 | xhigh | VC-03 |
| VC-05 | Store: schema, audio/locations/groups (dedupe), float16 vectors, model id | M1 | Sonnet 5.5 | high | VC-01 |
| VC-06 | Audio: symphonia decode from files or streams, resample, windowing, tags, CRC32 | M1 | Sonnet 5.5 | high | VC-01 |
| VC-07 | Volumes & roots: volume id, relative paths, nesting, offline/reconnect | M1 | Opus 5.5 | high | VC-05 |
| VC-08 | Search engine: max-sim, song/take-group rows, more-like-this, pack/kind filters, relative % | M1 | Opus 5.5 | medium | VC-04, VC-05 |
| VC-25 | Archives: zip + nested zip reading, spool, junk filter, extract cache, grouping rules | M1 | Opus 5.5 | high | VC-05, VC-06 |
| VC-09 | Scan job queue + pipeline: archives, dedupe, songs/takes, cancel/resume, prune | M1 | Opus 5.5 | high | VC-04, VC-06, VC-07, VC-08, VC-25 |
| VC-10 | `vc-cli`: add-folder, scan, search, eval (recall@10, MRR) | M1 | Sonnet 5.5 | medium | VC-09 |
| VC-11 | Eval on owner's library, model + template decision, `docs/EVAL.md` | M1 | Opus 5.5 | medium | VC-10 |
| VC-12 | Model manifest + resumable verified downloader, import, HF token | M2 | Sonnet 5.5 | high | VC-04 |
| VC-13 | Tauri shell: state, commands/events (tauri-specta), settings, logs, asset scope, plugins | M2 | Sonnet 5.5 | high | VC-09, VC-12 |
| VC-14 | Design pass (impeccable): direction + mock, owner approval | M2 | Opus 5.5 | high | VC-01 |
| VC-15 | Setup screen + Models panel UI | M2 | Sonnet 5.5 | medium | VC-13, VC-14 |
| VC-16 | Library sidebar UI: folders, scan progress, offline, scan errors | M3 | Sonnet 5.5 | medium | VC-15 |
| VC-17 | Search + results UI: chips, filters, match pill, offline rows, more-like-this | M3 | Sonnet 5.5 | medium | VC-15 |
| VC-18 | Player: asset protocol, best-window seek, prev/next, reveal, drag-out, star | M3 | Sonnet 5.5 | high | VC-17 |
| VC-19 | Shortlist view | M3 | Haiku 5.5 | medium | VC-18 |
| VC-20 | Drive reconnect + startup auto-rescan, setting toggle | M4 | Sonnet 5.5 | medium | VC-16 |
| VC-21 | Model update prompt + background re-index + atomic swap | M4 | Opus 5.5 | high | VC-12, VC-13 |
| VC-22 | Installer: NSIS per-user, icons, versioning, release smoke test | M4 | Sonnet 5.5 | medium | VC-19 |
| VC-23 | Polish pass (impeccable): empty/error states, keyboard, accessibility | M4 | Sonnet 5.5 | high | VC-19, VC-20 |
| VC-24 | README + user guide (install, SmartScreen, first run, troubleshooting) | M4 | Haiku 5.5 | medium | VC-22 |
| VC-26 | Post-release follow-ups from the VC-23 review | M4 | Sonnet 5.5 | medium | VC-23 |

**Parallelism:** after VC-01, VC-02→03→04 (model track), VC-05/06 then VC-25 + VC-07 (engine track) and VC-14 (design) can run at once.
VC-12 can start as soon as VC-04 lands.
