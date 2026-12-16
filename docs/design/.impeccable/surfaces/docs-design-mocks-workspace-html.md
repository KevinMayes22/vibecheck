---
version: 1
slug: "docs-design-mocks-workspace-html"
primary_target: "docs/design/mocks/workspace.html"
related_targets: ["docs/design/mocks/setup-missing.html","docs/design/mocks/setup-downloading.html","docs/design/mocks/setup-token.html","docs/design/mocks/setup-ready.html","docs/design/mocks/scan.html","docs/design/mocks/scan-errors.html","docs/design/mocks/settings.html","docs/design/mocks/workspace-model-missing.html"]
---

# Surface brief: VibeCheck app shell (all v1 screens)

Scope: the whole v1 app surface rendered in mocks — Setup, workspace (sidebar, search header, results, player),
scan in progress, scan errors, Settings. Mode: **Operate**. Built code-led (operate surface; static HTML mocks).
Audience/job: see docs/design/PRODUCT.md. Constraints: Tauri WebView2, Tailwind 4 + Lucide, fonts bundled, no network.

Unattended run: the VC-14 agent ran as a delegated sub-agent with no channel to the owner; the decision round was not
served. The assigned direction was built; alternates are recorded in docs/design/DIRECTIONS.md for the owner.

## Direction contract

THESIS: VibeCheck is the archive shelf of a studio's tape library, not a streaming app. It refuses the category
default (near-black, rounded cards, a neon/violet accent, a waveform on every row) and instead files every result
like a labelled tape box: printed caption grid, hand-marked edit points, leader-coded states.

OWN-WORLD: ground is ferric-oxide brown-black (the colour of tape on the reel); panels are box-board umber; text is
label-card bone. State inks are leader tape colours: green leader = ready/online, red leader = corrupt/error, amber =
in progress. One reserved ink, grease-pencil yellow, marks "the spot": now playing, the playhead, the best window —
nowhere else. Archivo in two widths: condensed caps for printed field captions, normal width for data. Every
separator is a 1 px hairline rule (1 CSS px: WebView2 at 125–200 % Windows scaling has no reliable device-pixel rule);
regions are divided by rules, never by cards; no glows, no gradients; radii 2–4 px.

STORY: the user types a scene, sees songs filed as Pack › Song with a Vibe Match reading, hears the best moment first
(the grease-pencil mark), drags the winner into the edit. Offline drives and zipped packs stay on the shelf, dimmed,
never lost.

FIRST VIEWPORT: 1280×800 workspace. Left 248 px shelf (app mark; Library roots with volume label, path, track count,
online/offline; live scan block; Scan errors; Shortlist; Settings). Top: a 40 px search field (52 px band) across the work area
with query, preset chips row beneath, All/Music/SFX segmented control and filters right. Centre: results table with
a fixed column grid (rank, play, title + Pack › Song label, kind, time, best-at, Vibe Match). Bottom 76 px player bar
spanning the window: transport, title, the splice strip, time, volume, star/reveal/drag/extract.

FORM: grounded candidate 3 of 7 (reel-to-reel tape boxes and their labels), seed:117aeaa99e53a394.
Signature move: **the splice strip** — the player timeline drawn as the track's 10-second windows spliced end to end,
each segment's height and ink weight = that window's match to the query (played segments ink up), the best window marked with a grease-pencil tick that
"Jump to best" seeks to. Raises: hairline-rule discipline (from centre-rail reference setting); short whole-pixel type
scale, hierarchy by width and weight (from bitmap specimen); one reserved ink for the active spot (from orienteering
map); fixed column grid, state restyles a row without moving it (from split-flap board).

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
