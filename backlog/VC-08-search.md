---
id: VC-08
title: Search engine: matrix, max-sim, result rows (songs/take groups), more-like-this, filters, relative %
status: todo
milestone: M1
model: claude-opus-5-5
effort: medium
depends-on: [VC-04, VC-05]
branch: agent/vc-08-search
---

## Goal
Fast, correct ranking over all window vectors in RAM, returning one row per song or take group.

## Scope
- `vc-core::search`: load the active model's vectors into a contiguous float16 matrix + window->audio index; compute in
  f32 chunks. Incremental append/remove per audio (used during scans) without a full rebuild.
- Audio score = max window cosine, mean as tie-breaker; keep the best window's `start_sec`.
- **Result rows** (PLAN section 4): a song row is scored by its Main audio; a take group row by its best take (and
  remembers which take); other audio is its own row. Each row carries its versions/takes list.
- Text query -> template wrap (configurable, raw toggle) -> text embedding. More-like-this: query = the row's
  representative mean window vector, excluding that row.
- Filters: duration range, root, **pack**, **kind (All / Music / SFX)**, online-only (online root set passed in; a row is
  online if any location of its audio is online). Tag text (title/artist/album): decide and document whether it is a
  filter or a score boost.
- Results: top_k rows with raw cosine and relative % (min-max over the returned set; one result = 100%).
- Benchmark at 1.2M windows: target < 100 ms/query; report memory.

## Acceptance
- Tests with synthetic vectors: max-sim, tie-break, song row uses Main only, take group ranks by best take and reports it,
  filters (pack, kind, online), more-like-this excludes self, relative %.
- Fixture sanity: "upbeat acoustic" ranks the acoustic fixture above the dark ambient one.

## Log
- 2026-12-16 created.
- 2026-12-16 coordinator: added songs/take groups, pack and kind filters after surveying the owner's library.
- 2026-12-16 coordinator (VC-05 review F7): add an #[ignore] benchmark loading 1.2M float16 window rows via store::load_embedding_matrix; report load time and memory; consider cache_size/mmap_size for the load.
- 2026-12-16 coordinator: owner approved VC-14 splice-strip player timeline → search must also return a **per-window match score for the playing track** (every stored window: start_sec + score for the current query), cheap since all window vectors are stored. Expose it as an API VC-13/VC-18 can call for the now-playing track.
- 2026-12-16 coordinator (VC-14 review M1): per-window score contract for the splice strip — return, for the playing track and current query, every stored window as `{start_sec, len_sec, s}` where `s` ∈ [0,1] is computed in Rust (min-max against the same result-set range as Vibe Match, clamped) plus raw cosine. React only maps s → height/ink. Windows follow VC-06's windowing (cap 24 evenly spread ⇒ non-contiguous; ≤15 s ⇒ one window; partial tail).
- 2026-12-16 coordinator (VC-04): query = TextEncoder::embed(&[apply_template(DEFAULT_QUERY_TEMPLATE, q)]); rows are L2-normalised; > 512 tokens → TextTooLong (VC-04 follow-up adds a char-length cap).
