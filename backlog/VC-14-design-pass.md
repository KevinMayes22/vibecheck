---
id: VC-14
title: Design pass (impeccable): direction + mock, owner approval
status: done
milestone: M2
model: claude-opus-5-5
effort: high
depends-on: [VC-01]
branch: agent/vc-14-design-pass
---

## Goal
A distinctive dark studio direction the owner approves before UI build starts.

## Scope
- Use the **impeccable** skill. Screens: Setup (models missing/downloading/ready, token prompt), main workspace (sidebar,
  search header with chips, results, bottom player), offline row state, scan in progress, Settings.
- Deliver `docs/design/` with DESIGN.md (tokens: colour, type, spacing, radii, motion) and static HTML/PNG mocks.
- Tailwind theme tokens file ready for VC-15+.

## Acceptance
- **Owner approves the mock** (coordinator relays). Status stays `review` until approved.

## Log
- 2026-12-16 created.
- 2026-12-16 design agent (Opus 5.5): ran impeccable unattended (no channel to owner): PRODUCT.md inferred from PLAN, direction roll
  seed:117aeaa99e53a394 assigned grounded candidate 3, "tape-box shelf" (oxide ground, bone ink, one reserved grease-pencil
  yellow, leader-tape state colours, Archivo in two widths, signature splice strip in the player). Alternates for the owner in
  docs/design/DIRECTIONS.md.
- 2026-12-16 delivered docs/design/ (DESIGN.md, DIRECTIONS.md, PRODUCT.md, 9 self-contained HTML mocks + 11 PNGs at 2x,
  generator tools/build-mocks.mjs + shoot-mocks.sh) and src/styles/theme.css (Tailwind 4 @theme; default palette and text
  scale removed) with bundled Archivo woff2 (OFL) in src/styles/fonts/. src/index.css now imports the theme (replaces its
  placeholder body styles) so pnpm build validates it.
- 2026-12-16 finish review (fresh impeccable reviewer): fix → 8 material fixes applied → verdict pass 7 resolved, 1 partial
  (800 px rationale, now in DESIGN.md) + 1 regression (Settings model ids) fixed. Detector: 106 cramped-padding false
  positives on fixed-height centred rows; label badge raised to 20 px.
- 2026-12-16 gates: cargo fmt --check OK; clippy -D warnings OK; cargo test 2 passed / 0 failed; pnpm build OK; pnpm test
  1 passed. Status stays review until the owner approves the mocks.
- 2026-12-16 coordinator: owner reviewed the mocks and **approved 'tape-box shelf' as is**; per-window scores for the splice strip added to VC-08/VC-18; <1024 px column drop OK; PRODUCT.md inferred facts confirmed (used beside Premiere/Resolve/Reaper in a dim room; full keyboard + WCAG AA). Declined the optional impeccable self-update for now.
- 2026-12-16 coordinator: Opus review MERGE WITH FOLLOW-UPS (no blockers); merged to main. Follow-ups logged on VC-08, VC-13, VC-15, VC-18.
