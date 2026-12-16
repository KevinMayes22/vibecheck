---
id: VC-14
title: Design pass (impeccable): direction + mock, owner approval
status: todo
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
- 2026-12-16 coordinator: owner reviewed the mocks and **approved 'tape-box shelf' as is**; per-window scores for the splice strip added to VC-08/VC-18; <1024 px column drop OK; PRODUCT.md inferred facts confirmed (used beside Premiere/Resolve/Reaper in a dim room; full keyboard + WCAG AA). Declined the optional impeccable self-update for now.
