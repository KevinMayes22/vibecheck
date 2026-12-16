---
id: VC-08
title: Search engine: matrix, max-sim, more-like-this, filters, template, relative %
status: todo
milestone: M1
model: claude-opus-5-5
effort: medium
depends-on: [VC-04, VC-05]
branch: agent/vc-08-search
---

## Goal
Fast, correct ranking over all window vectors in RAM.

## Scope
- `vc-core::search`: load the active model's vectors into a contiguous float16 matrix + window->track index; compute in
  f32 chunks. Incremental append/remove per track (used during scans) without a full rebuild.
- Track score = max window cosine, mean as tie-breaker; return the best window's `start_sec`.
- Text query -> template wrap (configurable, raw toggle) -> text embedding. More-like-this: query = the track's mean
  window vector, excluding the track itself.
- Filters: duration range, root, online-only (online root set passed in). Tag text (title/artist/album): decide and document
  whether it is a filter or a score boost.
- Results: top_k with raw cosine and relative % (min-max over the returned set; one result = 100%).
- Benchmark at 1.2M windows: target < 100 ms/query; report memory.

## Acceptance
- Tests with synthetic vectors: max-sim, tie-break, filters, more-like-this excludes self, relative %.
- Fixture sanity: "upbeat acoustic" ranks the acoustic fixture above the dark ambient one.

## Log
- 2026-12-16 created.
