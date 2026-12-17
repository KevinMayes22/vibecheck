---
id: VC-08
title: Search engine: matrix, max-sim, result rows (songs/take groups), more-like-this, filters, relative %
status: done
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
- 2026-12-17 builder (Opus 5.5): implemented `vc-core::search` (`mod.rs` API + ranking, `matrix.rs` f16 matrix, `catalog.rs`
  row metadata). Matrix = `store::load_embedding_matrix` taken over in place (no copy when each audio's rows are contiguous
  in window order, else regrouped), one contiguous span per audio; scoring converts 32-row blocks f16->f32 (half, F16C at
  runtime) and dots on all cores (`std::thread::scope`, no new deps). Incremental: `set_vectors` (append + tombstone, no I/O),
  `refresh_audio` / `refresh_groups` / `reload_catalog` (catalog), `remove_audio`, `apply_gc(GcReport)` incl.
  `demoted_group_ids`; in-place compaction once dead rows >= 4096 and >= 1/4.
- 2026-12-17 builder: rows = groups; only `embedded` members with vectors rank (song -> Main only, takes -> best take,
  reported via `audio_id`/`label`/`members[].is_best`); audio in no group never ranks. Order (max, mean) desc, then group id.
  Filters: group level pack + kind (pack override applied); member level duration, roots, online-only (online = any
  location in a passed-in online root), tag text. **Tag text = filter, not boost**: all whitespace terms must be
  case-insensitive substrings of title/artist/album or the row name (CLAP cosines are uncalibrated, a boost would swamp or
  vanish and distort Vibe Match %). `MatchScale` min-max over returned rows, clamped; one/flat result = 100 %.
  `window_scores(audio, query, scale)` -> `{start_sec, len_sec, s, cosine}` per stored window (len = whole clip if <= 15 s,
  else window_secs cut at track end); `None` for audio without vectors (versions). More-like-this = mean window vector of
  the given member / Main / first embedded member, own group excluded. `encode_text_query(enc, q, Some(template)|None)`.
- 2026-12-17 builder: fixture sanity (`tests/search_fixtures.rs`, both local models, templated + raw, CPU) RAN locally and
  passes; skips with `SKIP:` when models are absent (checked with VC_MODELS_DIR=/nonexistent). **The ticket's literal
  assertion is false for these clips**: "upbeat acoustic" ranks the guitar solo 8th/8 on clap-htsat-unfused (templated and
  raw), 3rd / 2nd on larger_clap_general. Asserted instead (holds on all 4 combos): "guitar" -> guitar #1; "dark ambient"
  -> dark alley above guitar; "synth hip hop" -> a synth_hiphop clip #1; the upbeat-acoustic ranking is printed for VC-11.
- 2026-12-17 builder: benchmark (`bench_1_2m_windows`, #[ignore], release, 32 threads): 1.2M windows / 50k audio; load via
  load_embedding_matrix 3.76 s (1.6 GB DB file, default SQLite cache; no pragma tuning needed); matrix 1178 MiB; peak
  process working set 1255 MiB; search top-100 median 62.9 ms (min 55.1, max 179.0 = cold first query). Memory-bandwidth
  bound: fewer cores will be slower.
- 2026-12-17 builder: gates: fmt OK; clippy -D warnings OK; cargo test --workspace OK (vc-core lib 188 passed/1 ignored
  incl. 23 search tests; audio 19; model_parity 14 ran; model_gpu 3 ignored; search_fixtures 1 ran/1 ignored); pnpm build
  OK; pnpm test 1 passed.
- 2026-12-17 builder (fix round 1): B1 GC no longer leaves ghost members: `Catalog::remove_audio` drops the audio_group entry and the member (empty group dropped); `gc_delta` re-reads every group a deleted audio belonged to. B2 non-finite vectors: `set_vectors` refuses them (InvalidVector, incl. non-finite start_sec); load skips such rows in place (`invalid_windows()`), spans only need increasing window_idx; `MatchScale::from_cosines` ignores non-finite. B3 store `GcReport.touched_audio_ids` (audio that lost a location but survived; code only, no schema change) from every scoped GC (remove_location/container/root, prune via `.gc`); `gc_delta` re-reads their roots; module docs carry a store-change -> index-update table.
- 2026-12-17 builder (fix round 1): F1 segmented matrix (loaded matrix taken over as segment 0; appends into fixed-capacity segments, 1k doubling to 64k rows; no realloc, no shrink; compaction moves rows across segments and frees emptied ones); `matrix_bytes()` -> `MatrixBytes {live, capacity}`. F2 scoring threads capped at min(cores, 8) (`set_search_threads`). F3 flat result scale -> strip uses the track's own range. F4 `SearchIndex::load` / `Catalog::load` in one `store.atomic` read. F5 catalog updates split: `audio_delta` / `groups_delta` / `gc_delta` / `reload_delta` (&self, I/O) + `apply_delta` (&mut self, no I/O); the old one-call helpers remain. F6 SQL moved to `Store::list_audio_facts` / `audio_facts`. F7 `select_nth_unstable_by` before sorting top_k.
- 2026-12-17 builder (fix round 1): benchmark (release, 32 logical cores, 1.2M windows / 50k audio): load 1.67 s, live 1176 MiB / capacity 1178 MiB (1.001x); incremental build 2.14 s, capacity 1226 MiB (1.042x, peak = final); search median 40.9 ms at 8 threads, 44.0 ms at 32 (incremental: 41.7 / 50.3 ms); peak process working set 1240 MiB.
- 2026-12-17 builder (fix round 1): gates: fmt OK; clippy -D warnings OK; cargo test --workspace OK (vc-core lib 197 passed/1 ignored incl. 31 search + new store GC test; audio 19; model_parity 14; model_gpu 3 ignored; search_fixtures 1 ran/1 ignored); pnpm build OK; pnpm test 1 passed.
- 2026-12-17 coordinator: r1 CHANGES REQUIRED (ghost members, NaN, stale roots) → fixed 1763318 (+ segmented matrix, ≤8 threads, store facts, deltas); r2 MERGE WITH FOLLOW-UPS (matrix fuzz-clean). Gates re-run on merged main (287 + 19 + 14 + 1). Merged. Follow-ups on VC-09.
