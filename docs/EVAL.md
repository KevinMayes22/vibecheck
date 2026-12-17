# VibeCheck — M1 retrieval eval (VC-11)

Decides the shipped model, query template and windowing (PLAN §3, §4). Owner decision goes in PLAN §10.

## Recommendation

1. **Ship `Xenova/clap-htsat-unfused`** as published. `larger_clap_general` does **not clearly beat it**: both find
   9/20 expected rows in the top 10 (music 5/12, SFX 4/8 for each). Its best template ranks hits higher (MRR@10 0.227 vs
   0.166), but most of that gap comes from two SFX queries landing at rank 1. On 20 queries that is not a clear win,
   and it would mean self-hosting the ONNX files.
2. **Search the raw query by default (no caption template).** The PLAN §4 default `This is a piece of music that sounds
   like: {query}` is the *worst* setting for unfused (3/20). It turns every top 10 into music and makes two tracks
   appear in the top 10 of **every** query (see Hubs). Kind-specific templates did not help. The template becomes an
   opt-in setting; the "exact query" behaviour becomes the default.
3. **Keep the windowing at 10 s stride, 24-window cap.** A 5 s stride costs 45 % more vectors and 24 % more scan time
   but does not change recall (tested on larger_clap_general).

The models do **not** split by kind: recall is equal for Music and for SFX. larger_clap_general + `This is a sound of
{query}` ranks hits higher in both (music MRR@10 0.161 vs 0.121, SFX 0.325 vs 0.233). If the owner reads that as a
clear win, the alternative is to ship larger_clap_general with the template `This is a sound of {query}`
(not raw, which is much worse for that model). That needs the `KevinMayes22/vibecheck-models` repo (owner approval
before creating it) with the ONNX files attached to a release.

## Setup

- Library: `E:\Ovani Music` (read-only USB HDD, PLAN §7), indexed whole, one root: 20,356 audio locations
  (5,028 loose, 9,822 in on-disk zips, 5,506 in 47 inner zips; 130 zips on disk).
- Queries: `eval/queries.toml`, the 20 queries the owner approved (12 Music, 8 SFX). A query is a hit when its
  `expect` or `also` row (pack + song / take-group name) is within the first 10 rows.
- Metrics: **R@10** = recall@10. **MRR@10** = mean reciprocal rank, counting only ranks ≤ 10 (0 otherwise).
  MRR over the first 100 rows is in the raw outputs and ranks the configurations the same way.
- Search = the app's ranking: track score is the max over windows, one row per song / take group / single.
  "All kinds" = the app default (All). "Kind filter" = searching only the query's own kind (the Music / SFX toggle).
- Databases (outside the library, `%TEMP%\vibecheck-eval\`): `unfused-s10c24.db`, `larger-s10c24.db`,
  `larger-s5c24.db`. Device DirectML (RTX 5070 Laptop). Command:
  `vc-cli --db <db> eval eval/queries.toml --no-scan --model <model> --template <t>... [--raw] [--kind-filter]`.
- Templates:
  - **raw**: the query as typed.
  - **t1**: `This is a piece of music that sounds like: {query}` (PLAN §4 default).
  - **t2**: `This is a sound of {query}`.
  - **kind**: Music queries use t1 and SFX queries use `This is a sound effect of {query}`.
  - Also tried, all-kinds only: `The sound of {query}`, `{query}, music`, and t2 for Music + the SFX template.

## Results

### Both models × templates — all kinds (app default)

| model | template | music R@10 | music MRR@10 | SFX R@10 | SFX MRR@10 | all R@10 | all MRR@10 |
|---|---|---|---|---|---|---|---|
| unfused | **raw** | **5/12 42 %** | 0.121 | **4/8 50 %** | 0.233 | **9/20 45 %** | 0.166 |
| unfused | t1 | 2/12 17 % | 0.093 | 1/8 12 % | 0.062 | 3/20 15 % | 0.081 |
| unfused | t2 | 0/12 0 % | 0.000 | 3/8 38 % | 0.091 | 3/20 15 % | 0.036 |
| unfused | kind | 2/12 17 % | 0.093 | 1/8 12 % | 0.062 | 3/20 15 % | 0.081 |
| larger | raw | 5/12 42 % | 0.061 | 4/8 50 % | 0.161 | 9/20 45 % | 0.101 |
| larger | t1 | 4/12 33 % | 0.118 | 2/8 25 % | 0.056 | 6/20 30 % | 0.093 |
| larger | **t2** | **5/12 42 %** | **0.161** | **4/8 50 %** | **0.325** | **9/20 45 %** | **0.227** |
| larger | kind | 4/12 33 % | 0.118 | 2/8 25 % | 0.156 | 6/20 30 % | 0.133 |

### Both models × templates — kind filter (Music / SFX toggle set to the query's kind)

| model | template | music R@10 | music MRR@10 | SFX R@10 | SFX MRR@10 | all R@10 | all MRR@10 |
|---|---|---|---|---|---|---|---|
| unfused | **raw** | **6/12 50 %** | 0.130 | **4/8 50 %** | 0.233 | **10/20 50 %** | 0.171 |
| unfused | t1 | 2/12 17 % | 0.093 | 1/8 12 % | 0.062 | 3/20 15 % | 0.081 |
| unfused | t2 | 1/12 8 % | 0.009 | 3/8 38 % | 0.203 | 4/20 20 % | 0.087 |
| unfused | kind | 2/12 17 % | 0.093 | 1/8 12 % | 0.062 | 3/20 15 % | 0.081 |
| larger | raw | 6/12 50 % | 0.111 | 4/8 50 % | 0.161 | 10/20 50 % | 0.131 |
| larger | t1 | 4/12 33 % | 0.118 | 3/8 38 % | 0.087 | 7/20 35 % | 0.106 |
| larger | **t2** | 5/12 42 % | **0.166** | 4/8 50 % | **0.325** | 9/20 45 % | **0.230** |
| larger | kind | 4/12 33 % | 0.118 | 2/8 25 % | 0.156 | 6/20 30 % | 0.133 |

The kind filter adds at most one hit. It mostly helps where a template pushes everything to one kind.

### Other templates (all kinds; R@10, MRR over 100 rows)

| template | unfused all | larger all |
|---|---|---|
| `The sound of {query}` | 3/20 (music 1, SFX 2), 0.055 | 6/20 (music 4, SFX 2), 0.131 |
| `{query}, music` | 5/20 (music 4, SFX 1), 0.123 | 7/20 (music 5, SFX 2), 0.130 |
| t2 for Music + `This is a sound effect of {query}` for SFX | 1/20, 0.045 | 7/20, 0.167 |

`This is a sound effect of {query}` lowers SFX recall for **both** models (larger 4/8 → 2/8), so a sound-effect
template does not rescue SFX.

### Per-query rank of the first expected row (all kinds)

`-` = not in the first 100 rows; parentheses = beyond 10.

| # | kind | query | unfused raw | unfused t1 | larger raw | larger t2 |
|---|---|---|---|---|---|---|
| 1 | music | rainy day jazz in a smoky bar | 2 | - | 10 | 1 |
| 2 | music | chill lo-fi beat for studying with a cup of tea | 4 | (13) | 6 | 5 |
| 3 | music | cozy coffee shop background music | - | (97) | - | - |
| 4 | music | epic battle with huge drums and choir | (44) | (21) | (35) | (41) |
| 5 | music | secret agent sneaking around at night | (51) | (95) | - | - |
| 6 | music | 80s neon shopping mall synthwave | - | - | (20) | (52) |
| 7 | music | retro 8-bit video game title screen | (84) | 9 | - | - |
| 8 | music | gentle sad piano and strings saying goodbye | 4 | - | 10 | - |
| 9 | music | city at night in the rain, ambient pads | (98) | (74) | - | 2 |
| 10 | music | lonely bard playing a lute in a tavern | (33) | - | (25) | (21) |
| 11 | music | groovy funk on a sunny day | 5 | (31) | 6 | 8 |
| 12 | music | dreamy heavenly choir floating in the clouds | 4 | 1 | 5 | 9 |
| 13 | sfx | lion roaring | (29) | - | (21) | - |
| 14 | sfx | cat purring up close | 2 | 2 | 2 | 2 |
| 15 | sfx | ship's bell ringing | 1 | - | - | - |
| 16 | sfx | pirate cannon firing | - | - | - | - |
| 17 | sfx | glass window shattering | 9 | - | 7 | (17) |
| 18 | sfx | cartoon spring boing | 4 | - | 2 | 1 |
| 19 | sfx | crowd cheering in a stadium | (29) | - | 7 | 10 |
| 20 | sfx | helicopter flying in the distance | (36) | - | (92) | 1 |

The two best configurations hit **different** queries:

- unfused raw only: #8, #15, #17.
- larger t2 only: #9, #19, #20.

Six queries are hit by both. A query set this small cannot separate them on recall. Queries #3, #4, #5, #10, #13
and #16 fail everywhere. Their expected rows were guessed from titles, so some may simply be wrong expectations
(e.g. "pirate cannon firing" never finds `Cannon Ball` / `Cannon Ready`).

## Windowing variant (larger_clap_general)

| windowing | windows | scan time | all R@10 (raw / t1 / t2) | all MRR, 100 rows (raw / t1 / t2) |
|---|---|---|---|---|
| stride 10 s, cap 24 | 18,490 | 924.6 s | 9 / 6 / 9 | 0.110 / 0.109 / 0.234 |
| stride 5 s, cap 24 | 26,878 (+45 %) | 1,142.0 s (+24 %) | 9 / 6 / 9 | 0.126 / 0.151 / 0.234 |

Recall is identical. A 5 s stride helps t1 only, and t1 is not a candidate. **Keep 10 s / 24.** The unfused model was
not re-indexed at 5 s; its windows go through the same pipeline, so no different outcome is expected.

## Throughput and footprint

Full first scan of the whole library with larger_clap_general, 10 s / 24, DirectML. Read from the USB HDD, written
to the internal SSD.

| | value |
|---|---|
| wall time | 924.6 s (15 m 25 s) |
| locations | 20,356 → **1,321 locations/min** |
| embedded (unique audio actually run through the model) | 8,594 → **558 items/min** |
| windows | 18,490 → **20.0 windows/s** (wall-clock, I/O and decode included) |
| scan errors | 0 |
| 5 s stride variant | 1,142.0 s, 26,878 windows → 23.5 windows/s |

Dedupe:

- 20,356 locations hold 10,072 unique audio.
- 1,478 of those are song versions (Intensity / Cut), which are kept but not embedded.
- So **8,594 items are embedded for 20,356 locations: 58 % fewer embeddings.**
- The scanner's duplicate counter reports 8,646 locations skipped as already-seen audio. The `Extracted\` copies and
  the three `Mixtape Vol. 1.zip` copies cost nothing beyond reading them.
- An unchanged rescan takes 3.3 s (VC-09 smoke scan of the same library).

Database size:

| DB | size |
|---|---|
| unfused, 10 s / 24 | 33.1 MB |
| larger, 10 s / 24 | 32.5 MB |
| larger, 5 s / 24 | 44.6 MB |

RAM for vc-cli during the larger scan, sampled every 15 s:

- working set: typically 0.3–1.1 GB, **peak 1.19 GB**
- private bytes: 2.1–3.1 GB, mostly ONNX Runtime / DirectML allocations and the decode pool

Spool time: the CLI does not report time spent spooling the 47 inner zips separately. The progress log shows each
nested pack passing in well under a minute.

**Not measured:** the full-scan time for **unfused**. Its scan log was lost when the previous run was cut off, and the
brief said not to rescan. VC-09's smoke scan of the same library took 1,221 s on an earlier pipeline. The unfused
audio tower is smaller (HTSAT-tiny vs HTSAT-base), and the scan reads the same bytes from the same disk, so it should
be no slower than the larger numbers above.

## Hub finding

`hubs.sh` printed the top 10 of every eval query under raw, t1 and t2, for both models. It counted how often the same
row appears.

| model | template | most frequent rows (out of 20 top-10s) | music / SFX rows in all top-10s |
|---|---|---|---|
| unfused | raw | `Medieval Theme` 3; nothing else above 2 | 83 / 117 |
| unfused | **t1** | **`Positive Pop › Look Around` 20, `Abstract Experimental Track #1` 20**, `A Long Way` 7, `Classic Dynamic Track` 7 | **190 / 10** |
| unfused | t2 | `A Long Way` 6, `Abstract Experimental Track #1` 6 | 111 / 89 |
| larger | raw | `Restaurant Loop` 4, `Pub Loop` 4 | 81 / 119 |
| larger | t1 | max 3 (`Logo`, `Jazz Vol2 Strange Apple`, …) | 177 / 23 |
| larger | t2 | `A Long Way` 4 | 98 / 102 |

- With the music template, unfused has two **hub vectors**. They are in the top 10 of every query, sound effects
  included, which confirms the VC-09 observation. Raw queries have no hubs, and their top 10s mix kinds the way the
  queries do.
- larger_clap_general is much less hub-prone under any template.
- Shipping unfused with **raw** queries avoids the hubs without any hubness mitigation (e.g. CSLS / centering). That
  mitigation stays a "later" item, not a v1 need.

Side observation: the same title can show twice in one top 10, when a non-Ovani bundle (`Game Music\…`) ships a track
as both WAV and MP3, or as `X` and `X (Looped)`. The audio differs, so this is correct dedupe behaviour, not a bug.

## Kind heuristic

Rule (PLAN §4): Music if duration ≥ 30 s, SFX if a folder or zip above contains `SFX` / `Sound FX` / `VO`.

- **Short music labelled SFX:** `Logos Pack – Action Games › Logo` (take group, 10 takes) and `Logo 1 (Short)` /
  `Logo 3 (Short)` are music stingers under 30 s. VC-09 also saw `Motivational Uplifting Indie Pop (Short2 Looped)`
  and `Cinematic Heroical Loops › Hope`. `Player Status Sound FX Pack › Musical Bless` is SFX by its pack, which is
  correct.
- **No SFX labelled Music:** none of the 863 distinct top-10 rows. Long ambience loops (`Pub Loop`,
  `Restaurant Loop`) are correctly SFX by the `Sound FX` name rule.
- Effect on this eval is small: with the kind filter, raw gains one music hit for either model.
- The per-pack override (PLAN §4, in the UI) is the right fix for the logo/stinger packs. A pack-name rule
  (`Music` in the pack name → Music) would also catch them; owner's call.
- Unexplained: `larger-s5c24.db` counts 989 Music rows vs 992 in both 10 s DBs, with the same files. Kind should not
  depend on windowing. Flagged for follow-up; it does not affect the results above.

## Caveats

- 20 queries; one query moves recall by 5 points (8 points for Music, 12.5 for SFX).
- The expected rows were drafted from titles, not by listening.
- Ranks are for the songs' Main files (versions are not embedded).
- Raw outputs and logs are kept in `%TEMP%\vibecheck-eval\` (`final-*.txt`, `final-kind-*.txt`, `extra*.txt`,
  `larger-s5.txt`, `hubs-*.txt`, `scan-larger*.log`, `ram.log`). Earlier MRR-only runs (`unfused-*.txt`,
  `larger-*.txt`) agree with the final ones.
