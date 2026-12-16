# Product

<!-- impeccable:product-schema 1 -->

> Written by the VC-14 design agent from `docs/PLAN.md` (settled 2026-12-16). No interview round was held: the agent ran
> as a delegated sub-agent with no channel to the owner. Every fact below is sourced from PLAN.md; items marked
> *(inferred)* are the agent's reading and are for the owner to confirm when approving the VC-14 mock.

## Platform

web (Tauri v2 WebView2 desktop app, Windows 11 only in v1; minimum window 800 × 560, default 1200 × 800)

## Users

The owner plus a few friends. They cut video, build games or make content, and own large royalty-free music and SFX
libraries (e.g. 83 Ovani packs, ~98 GB on a 4 TB USB drive). Their job: find the right cue for a scene fast, audition
it, and drag it into a DAW/NLE. *(inferred)* They use VibeCheck alongside Premiere/Resolve/Reaper, often in a dim room,
switching between windows mid-edit.

## Product Purpose

Local AI semantic search and audition for audio libraries. Type a mood or scene ("rainy day in a graveyard"), get
ranked tracks, audition instantly at the best-matching moment, drag the winner into the edit. Success: the right cue
is in the top rows and playing within seconds of typing, with nothing leaving the machine.

## Positioning

Search by how the audio *sounds* (CLAP embeddings over every 10 s window), not by filename or vendor tags; reads
packs where they live (zips, nested zips, offline drives) without unpacking or writing to the library; fully offline,
no telemetry.

## Operating Context

- First run: Setup screen to download the two ONNX models (consent required, sizes shown, resumable, verified).
- Adding library roots (folders, often on external drives that come and go); scans can take a long time and run in
  the background while search keeps working.
- Search → results table (one row per song or take group) → bottom player → drag-out / reveal / extract / star.
- Offline drives: tracks stay listed, greyed, with a "Connect {volume label} to play" toast.

## Capabilities and Constraints

- Features and states are fixed by PLAN §5: preset chips, All/Music/SFX, Pack › Song badge, kind, duration,
  Vibe Match % (min-max within the result set, raw cosine in tooltip), "+N versions" / "N takes" expander, more like
  this, duration/folder/pack filters, Online-only toggle, shortlist, scan errors panel, Settings (device, models,
  HF token, query template toggle, auto-rescan, open logs folder).
- Model states: Missing | Downloading | Verifying | Ready | Corrupt; search and scan disabled while a model is missing;
  shortlist and playback still work.
- All logic in Rust; React only renders. Tailwind 4 + Lucide icons. No network at runtime except consented model
  downloads, so fonts and assets must be bundled.

## Brand Commitments

- Name: **VibeCheck**. User-facing term for the score: **Vibe Match**.
- Dark "studio" aesthetic (PLAN §6, owner decision).
- Icons: Lucide.

## Evidence on Hand

- Real pack and track naming from the owner's Ovani library survey (PLAN §4/§7): Intensity N, Cut 30/60, Main,
  take letters, "SFX"/"Sound FX"/"VO" packs. Mock data uses this naming but invented titles; it is labelled synthetic.
- No logo or icon artwork beyond `src-tauri/app-icon.png` (placeholder).

## Product Principles

1. Ears first: every screen gets the user to hearing audio faster.
2. Honest state: model, scan, drive and archive states are always visible and never block what still works.
3. The library is sacred: nothing is written to it; offline is a state, not an error.
4. Private by construction: no network but consented downloads, no telemetry.

## Accessibility & Inclusion

*(inferred)* Full keyboard operation of search, results and player (VC-23 polish); WCAG AA contrast on the dark ground;
state never carried by colour alone (offline rows use an icon as well as greying).
