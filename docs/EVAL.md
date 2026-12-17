# VibeCheck — M1 retrieval eval (VC-11)

Decides the shipped model, query template and windowing (PLAN §3, §4), measured on the owner's library on 2026-12-17.
The owner's decision goes in PLAN §10.

## Recommendation

1. **Model: ship `Xenova/clap-htsat-unfused`** (the PLAN default). `larger_clap_general` does **not clearly beat it**:
   both best configurations find 9/20 (Music 5/12, SFX 4/8 each). Larger ranks its hits higher (MRR@10 0.227 vs
   0.166), but the two configurations find different songs (wins are disjoint, see per-query table), and 20
   single-target queries cannot separate them. Shipping larger would also mean self-hosting the ONNX files.
2. **Template: embed the query as typed (raw) by default.** For unfused, raw beats every template tested, on Music
   **and** SFX. The current music template (`This is a piece of music that sounds like: {query}`) is the worst
   setting (3/20 vs 9/20) and creates hub tracks. Kind-specific templates (a sound-effect template for SFX) did not
   help either model. So the "exact query" behaviour becomes the default; the template becomes an option, or is
   dropped.
3. **Windowing: keep 10 s stride, cap 24.** Stride 5 (tested on larger) changed no hit, and cost +45 % windows,
   +24 % scan time and +37 % DB size.

The models do **not** split by kind: recall is equal for Music and for SFX. If the owner prefers larger_clap_general
(higher MRR on both kinds, no hub), it must be paired with `This is a sound of {query}` (its raw MRR@10 is only
0.101). It also needs the public `KevinMayes22/vibecheck-models` repo (owner approval before creating it), with the
VC-03 ONNX files attached to a release.

## Setup

| | |
|---|---|
| Library | `E:\Ovani Music` (USB HDD, read-only), one root: 20,356 audio locations (5,028 loose, 9,822 in zips, 5,506 in 47 inner zips), 130 on-disk zips |
| Rows | 4,182: 371 songs (+1,478 versions), 1,790 take groups, 2,021 singles; 992 Music, 3,190 SFX |
| Queries | `eval/queries.toml`: the 20 owner-approved queries (12 Music, 8 SFX); one `expect` row each, plus optional `also` rows |
| Models | `xenova-clap-htsat-unfused` (DB = copy of the VC-09 smoke DB, `%TEMP%\vc09\smoke.db`) and `larger_clap_general` (our VC-03 export, `models\larger_clap_general`), scanned on DirectML (RTX 5070 Laptop 8 GB) |
| Windowing | s10c24 (PLAN §4) for both models; s5c24 for larger only |
| Search | the app's ranking (track score = max over windows; one row per song / take group / single). "All kinds" = app default; "kind filter" = search only the query's own kind (the Music / SFX toggle) |
| Metrics | **R@10** recall@10 (hit = an expect/also row in the first 10); **MRR@10** (reciprocal rank, 0 beyond 10); MRR over the first 100 rows where noted |

Templates:

| Label | Text |
|---|---|
| raw | the query as typed |
| t1 (current default) | `This is a piece of music that sounds like: {query}` |
| t2 (short neutral) | `This is a sound of {query}` |
| kind | Music queries: t1; SFX queries: `This is a sound effect of {query}` |

Command (per DB / model):
`vc-cli --db <db> --models-dir D:\src\Vibecheck\models eval eval\queries.toml --no-scan --model <m> --raw
--template "<t1>" --template "<t2>" [--kind-filter]`; the kind row adds `--template-sfx "This is a sound effect of
{query}"` to a t1 run.

## Results

### Both models × templates — all kinds (app default)

| model | template | Music R@10 | Music MRR@10 | SFX R@10 | SFX MRR@10 | All R@10 | All MRR@10 | All MRR (100) |
|---|---|---|---|---|---|---|---|---|
| unfused | **raw** | **5/12** | 0.121 | **4/8** | 0.233 | **9/20** | 0.166 | 0.175 |
| unfused | t1 | 2/12 | 0.093 | 1/8 | 0.062 | 3/20 | 0.081 | 0.090 |
| unfused | t2 | 0/12 | 0.000 | 3/8 | 0.091 | 3/20 | 0.036 | 0.056 |
| unfused | kind | 2/12 | 0.093 | 1/8 | 0.062 | 3/20 | 0.081 | 0.094 |
| larger | raw | 5/12 | 0.061 | 4/8 | 0.161 | 9/20 | 0.101 | 0.110 |
| larger | t1 | 4/12 | 0.118 | 2/8 | 0.056 | 6/20 | 0.093 | 0.109 |
| larger | **t2** | **5/12** | **0.161** | **4/8** | **0.325** | **9/20** | **0.227** | **0.234** |
| larger | kind | 4/12 | 0.118 | 2/8 | 0.156 | 6/20 | 0.133 | 0.151 |

### Secondary: kind filter (Music / SFX toggle set to the query's kind)

| model | template | Music R@10 | Music MRR@10 | SFX R@10 | SFX MRR@10 | All R@10 | All MRR@10 |
|---|---|---|---|---|---|---|---|
| unfused | **raw** | **6/12** | 0.130 | **4/8** | 0.233 | **10/20** | 0.171 |
| unfused | t1 | 2/12 | 0.093 | 1/8 | 0.062 | 3/20 | 0.081 |
| unfused | t2 | 1/12 | 0.009 | 3/8 | 0.203 | 4/20 | 0.087 |
| unfused | kind | 2/12 | 0.093 | 1/8 | 0.062 | 3/20 | 0.081 |
| larger | raw | 6/12 | 0.111 | 4/8 | 0.161 | 10/20 | 0.131 |
| larger | t1 | 4/12 | 0.118 | 3/8 | 0.087 | 7/20 | 0.106 |
| larger | **t2** | 5/12 | **0.166** | 4/8 | **0.325** | 9/20 | **0.230** |
| larger | kind | 4/12 | 0.118 | 2/8 | 0.156 | 6/20 | 0.133 |

The kind filter adds at most one hit; the kind mislabels below limit it.

### Other templates (all kinds; R@10, MRR over 100 rows)

| template | unfused | larger |
|---|---|---|
| `The sound of {query}` | 3/20 (Music 1, SFX 2), 0.055 | 6/20 (Music 4, SFX 2), 0.131 |
| `{query}, music` | 5/20 (Music 4, SFX 1), 0.123 | 7/20 (Music 5, SFX 2), 0.130 |
| t2 for Music + `This is a sound effect of {query}` for SFX | 1/20, 0.045 | 7/20, 0.167 |

`This is a sound effect of {query}` lowers SFX recall for **both** models (larger 4/8 → 2/8, unfused 4/8 raw → 1/8),
so a sound-effect template does not rescue SFX.

### Per-query ranks

Rank of the first expected row; `(n)` = beyond 10, `-` = not in the first 100. All kinds.

| # | kind | query | unfused raw | unfused t1 | unfused t2 | larger raw | larger t1 | larger t2 | larger t2 s5 |
|---|---|---|---|---|---|---|---|---|---|
| 1 | music | rainy day jazz in a smoky bar | 2 | - | - | 10 | 1 | 1 | 1 |
| 2 | music | chill lo-fi beat for studying with a cup of tea | 4 | (13) | (17) | 6 | 6 | 5 | 5 |
| 3 | music | cozy coffee shop background music | - | (97) | - | - | (69) | - | - |
| 4 | music | epic battle with huge drums and choir | (44) | (21) | (20) | (35) | (22) | (41) | (50) |
| 5 | music | secret agent sneaking around at night | (51) | (95) | - | - | (61) | - | - |
| 6 | music | 80s neon shopping mall synthwave | - | - | - | (20) | (50) | (52) | (57) |
| 7 | music | retro 8-bit video game title screen | (84) | 9 | (13) | - | (15) | - | - |
| 8 | music | gentle sad piano and strings saying goodbye | 4 | - | - | 10 | - | - | - |
| 9 | music | city at night in the rain, ambient pads | (98) | (74) | (97) | - | 8 | 2 | 2 |
| 10 | music | lonely bard playing a lute in a tavern | (33) | - | (51) | (25) | (12) | (21) | (22) |
| 11 | music | groovy funk on a sunny day | 5 | (31) | (21) | 6 | 8 | 8 | 8 |
| 12 | music | dreamy heavenly choir floating in the clouds | 4 | 1 | (15) | 5 | (21) | 9 | 9 |
| 13 | sfx | lion roaring | (29) | - | - | (21) | - | - | - |
| 14 | sfx | cat purring up close | 2 | 2 | 2 | 2 | 4 | 2 | 2 |
| 15 | sfx | ship's bell ringing | 1 | - | 10 | - | (57) | - | - |
| 16 | sfx | pirate cannon firing | - | - | - | - | - | - | - |
| 17 | sfx | glass window shattering | 9 | - | (18) | 7 | - | (17) | (17) |
| 18 | sfx | cartoon spring boing | 4 | - | - | 2 | 5 | 1 | 1 |
| 19 | sfx | crowd cheering in a stadium | (29) | - | - | 7 | - | 10 | 10 |
| 20 | sfx | helicopter flying in the distance | (36) | - | 8 | (92) | - | 1 | 1 |

Unfused raw vs larger t2, hit by hit: both find #1, #2, #11, #12, #14, #18. Only unfused finds #8, #15, #17; only
larger finds #9, #19, #20. Larger puts three hits at rank 1 (unfused one), hence its MRR lead. #3, #4, #5, #10, #13
and #16 fail everywhere.

## Windowing variant (larger_clap_general)

| windowing | windows | scan time | DB | All R@10 (raw / t1 / t2) | All MRR, 100 rows (raw / t1 / t2) |
|---|---|---|---|---|---|
| stride 10 s, cap 24 | 18,490 | 924.6 s | 32.5 MB | 9 / 6 / 9 | 0.110 / 0.109 / 0.234 |
| stride 5 s, cap 24 | 26,878 (+45 %) | 1,142.0 s (+24 %) | 44.6 MB (+37 %) | 9 / 6 / 9 | 0.126 / 0.151 / 0.234 |

No hit changes; stride 5 only helps t1, which is not a candidate. **Keep 10 s / 24.** Unfused was not re-indexed
at stride 5 (time).

## Throughput and footprint

Full first scan with larger_clap_general, DirectML, from the USB HDD to the internal SSD:

| | s10c24 | s5c24 |
|---|---|---|
| Wall time | **924.6 s (15.4 min)** | 1,142.0 s (19.0 min) |
| Locations / min | **1,321** | 1,069 |
| Audio embedded / min | **558** | 452 |
| Windows | 18,490 | 26,878 |
| Windows / s (wall-clock, I/O and decode included) | **20.0** | 23.5 |
| Scan errors | 0 | 0 |
| DB size | 32.5 MB | 44.6 MB |

- **Unfused**: not rescanned (the brief allowed reusing the VC-09 smoke DB). VC-09's scan of the same library took
  1,221 s for the same 18,490 windows (15.1 windows/s, DB 33.1 MB), through the `scan::smoke` harness on the first
  drive read of the day. The unfused audio tower is smaller, so it should be no slower than larger.
- **RAM** (vc-cli during the s10c24 scan, sampled every 15 s): peak working set **1.19 GB** (typically 0.5–1.1 GB);
  peak private bytes 3.06 GB, mostly ONNX Runtime / DirectML allocations. GPU memory in use system-wide was 7.5 GB
  of 8 GB at one sample (not per-process).
- **Dedupe**: 20,356 locations → 10,072 unique audio (the `Extracted\` copies and the three `Mixtape Vol. 1.zip`
  copies collapse; the scan reported 8,646 duplicate locations not re-embedded). Of those, 1,478 are song versions,
  which are kept but not embedded. So **8,594 audio are embedded for 20,356 locations (−58 %)**.
- **Spooling nested zips: not measured separately.** The scan report has no per-phase timings; spooling the 47
  inner zips is inside the 15.4 min. A phase timer (read / spool / decode / inference) would be a small CLI
  follow-up.
- Unchanged rescan: 3.3 s; search over the loaded index: 4–6 ms per query (both from VC-09).

## Hub track ("Abstract Experimental Track #1")

Counted how often each row (group id) lands in the top 10 of the 20 eval queries (`hubs-*.txt`, from `vc-cli
search --top-k 10`):

| model | raw | t1 (music template) | t2 |
|---|---|---|---|
| unfused | `Medieval Theme` 3/20; nothing else above 2 | **`Abstract Experimental Track #1` 10/20**, `A Long Way` 7, `Classic Dynamic Track` 7, `Look Around` 5 | `A Long Way` 6, `Abstract Experimental Track #1` 6 |
| larger | `Restaurant Loop` 4, `Pub Loop` 4 | max 3 (`Logo`, `Jazz Vol2 Strange Apple`, …) | `A Long Way` 4 |

- The hub is a property of **unfused plus a template**. A fixed caption prefix pulls every query vector into the same
  region, and a few tracks near it win everywhere. For example, "sword hit" under t1 returns only music, with
  Abstract Experimental Track #1 at #1. It disappears with raw queries. larger_clap_general has no real hub:
  Abstract Experimental Track #1 appears once in its 60 top-10 lists.
- **Cheap mitigation: raw queries by default** (the recommendation) removes it. If a template is ever kept, two
  cheap fixes fit the brute-force matmul:
  - (a) centre the vectors: subtract the library's mean audio vector from the audio vectors, and the template's
    empty-query embedding from the query;
  - (b) a CSLS-style per-track penalty: `score − mean cosine of the track to ~100 fixed probe queries`, computed
    once per index.

  Neither is implemented here; both would be product code.
- Side observation: the same title can show twice in one top 10 (`Positive Pop Music Pack > Look Around`, groups
  3881 and 3893). A non-Ovani bundle ships the track as different files (format / loop), so the audio differs. That
  is correct dedupe, not a bug.

## Kind heuristic

Rule (PLAN §4): Music if duration ≥ 30 s; SFX if a folder or zip above the file contains `SFX` / `Sound FX` / `VO`
(the name rule wins).

- **28 short music rows in 13 music packs are labelled SFX.** Examples:
  - `Logos Pack - Action Games`: 12 logo stingers;
  - `Action (& Combat) Percussion Loops`: 6 loops of 24–29 s;
  - `8Bit Action Game Loops > Victory / Defeat`;
  - `Cinematic Heroical Loops > Hope`;
  - `Motivational Uplifting Indie Pop (Short2 Looped)`;
  - `Mystical Music Loops > Mystical Loop #1`;
  - `Energy Hard Rock Pack > No Way Back_demo2`.

  The 81 footstep take groups in `OvaniFootStepsUnrealV0.0.6` have no "SFX" in their path and are correctly SFX by
  duration. No row in an SFX-named pack is labelled Music.
- **Recommendation:** when no name rule applies, give a short item its **pack's kind**: a pack with any song, or any
  item ≥ 30 s, is Music; otherwise SFX. That fixes all 28 and keeps the footsteps SFX. Keep the per-pack override.
- **Pipeline bug found (VC-09 area, not fixed here): a duplicate's kind and pack depend on scan order.** The same
  audio sits in `Game Music\bigactionmusicbundle1_…\Action Powerful Energy Themes\` and
  `…bundle2_…\!BONUS! Action Powerful Energy Loops\`.
  - The s10 scans named three of those groups after the first folder and labelled them Music.
  - The s5 scan named them after the second folder and labelled them **SFX**, although they last 130–184 s. That is
    why `larger-s5c24.db` has 989 Music rows vs 992.
  - It looks like the kind is computed without the duration when the group's lead location is a duplicate copy, and
    the lead choice is not stable between scans.
- Effect on this eval is small: the kind filter gains at most one Music hit.

## Caveats

- 20 queries with one expected row (plus `also`) each: one rank change moves recall by 5 points overall, 8 for
  Music, 12.5 for SFX. Differences below ~2 queries are noise.
- The expected rows were drafted from titles, not by listening, and strict labels undercount. Plausible answers rank
  above the expected row, e.g. "pirate cannon firing" → #1 `Cannon Barrage` (unfused raw); "lion roaring" → #4
  `Lion Roar Extended`. The labels were not changed; the queries are owner-approved.
- Unfused queries were encoded on CPU. Larger queries were encoded on both DirectML and CPU, with identical tables.
- Raw outputs, logs and DBs are in `%TEMP%\vibecheck-eval\` (`final-*.txt`, `final-kind-*.txt`, `extra2-*.txt`,
  `larger-s5.txt`, `hubs-*.txt`, `scan-larger*.log`, `ram.log`; `unfused-s10c24.db`, `larger-s10c24.db`,
  `larger-s5c24.db`). `extra-*.txt` is a mis-flagged run: `--template-music` overrode every set. Ignore it.
