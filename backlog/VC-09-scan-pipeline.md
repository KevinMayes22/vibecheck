---
id: VC-09
title: Scan job queue + pipeline, cancel/resume, prune + move detection
status: todo
milestone: M1
model: claude-opus-5-5
effort: high
depends-on: [VC-04, VC-06, VC-07, VC-08]
branch: agent/vc-09-scan-pipeline
---

## Goal
Index large libraries on slow external drives safely and incrementally.

## Scope
- `vc-core::scan`: backend-owned job queue (one scan at a time, others queued, dedupe same root).
- Pipeline: one reader thread per physical volume (sequential walk + reads) -> decode/resample pool (~half the cores)
  -> single inference thread batching ~32 windows -> writer (SQLite commit per track + search matrix append).
  Bounded channels for backpressure.
- Skip unchanged `(size, mtime)`; re-embed changed; new file whose fingerprint matches a missing track = move (keep embeddings).
- Pruning only when the volume is online and the root exists; if the root vanished on an online volume, stop with a
  `RootMissing` state awaiting user confirmation.
- Cancel stops after the current file; closing mid-scan is safe; a new scan resumes cheaply.
- Progress events (processed, total, skipped, errors, current file) throttled to <= 10/s; per-file errors to `scan_errors`.
- Search works during scans (matrix updated incrementally).

## Acceptance
- Integration tests on fixtures with a temp root: first scan, no-op rescan, modified file, moved file (embeddings kept),
  deleted file pruned, offline volume never pruned, vanished root asks, cancel mid-scan then resume, corrupt files counted.
- Throughput report on a real folder of the owner's library is NOT required here (VC-11).

## Log
- 2026-12-16 created.
