---
id: VC-19
title: Shortlist view
status: todo
milestone: M3
model: claude-haiku-5-5
effort: medium
depends-on: [VC-18]
branch: agent/vc-19-shortlist-view
---

## Goal
See and audition starred tracks.

## Scope
- Sidebar entry "Shortlist (N)"; view lists starred tracks (newest first) using the same row component as results
  (no match pill); unstar; play; reveal; drag-out; offline greyed.
- Backend commands already exist (VC-13); add none unless missing (then stop and report).

## Acceptance
- Component test: star from results appears in shortlist; unstar removes it.

## Log
- 2026-12-16 created.
- 2026-12-17 coordinator (VC-18 review): AIFF can't play in WebView2 — transcode to WAV in prepare_audio (backend) so AIFF tracks play/drag; add a backend cancel for 'Preparing pack' (stop the wasted copy); prune old dragout\ copies (LRU or on startup); optionally store inner-zip identity so cached nested plays work offline.
- 2026-12-17 coordinator: the VC-18 review backend follow-ups logged above (AIFF transcode, Preparing-pack cancel, dragout pruning, inner-zip identity) moved to a separate task (branch agent/vc-18-followups); VC-19 is the shortlist view only.
