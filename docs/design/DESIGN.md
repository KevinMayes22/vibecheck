---
name: VibeCheck
description: Local semantic search and audition for royalty-free music libraries, filed like a studio tape shelf.
colors:
  oxide-950: "#130d0a"
  oxide-900: "#1a130f"
  oxide-850: "#211a15"
  oxide-800: "#2a221c"
  rule: "#362f28"
  rule-strong: "#4f463e"
  bone-100: "#efebe1"
  bone-300: "#c4bdb1"
  bone-500: "#9a9185"
  bone-700: "#70675e"
  mark: "#f7cd3a"
  mark-ink: "#1d1406"
  leader-green: "#6fc884"
  leader-red: "#ef675a"
  leader-amber: "#f7ac4d"
typography:
  display:
    fontFamily: "Archivo, Segoe UI Variable Text, Segoe UI, system-ui, sans-serif"
    fontSize: "24px"
    fontWeight: 600
    lineHeight: "30px"
  heading:
    fontFamily: "Archivo, Segoe UI Variable Text, Segoe UI, system-ui, sans-serif"
    fontSize: "18px"
    fontWeight: 600
    lineHeight: "24px"
  title:
    fontFamily: "Archivo, Segoe UI Variable Text, Segoe UI, system-ui, sans-serif"
    fontSize: "15px"
    fontWeight: 500
    lineHeight: "20px"
  body:
    fontFamily: "Archivo, Segoe UI Variable Text, Segoe UI, system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: "20px"
  meta:
    fontFamily: "Archivo, Segoe UI Variable Text, Segoe UI, system-ui, sans-serif"
    fontSize: "12px"
    fontWeight: 400
    lineHeight: "16px"
  caption:
    fontFamily: "Archivo, Segoe UI Variable Text, Segoe UI, system-ui, sans-serif"
    fontSize: "11px"
    fontWeight: 600
    lineHeight: "16px"
    letterSpacing: "0.06em"
    fontVariation: "'wdth' 75"
  wordmark:
    fontFamily: "Archivo, sans-serif"
    fontSize: "18px"
    fontWeight: 800
    letterSpacing: "0.12em"
    fontVariation: "'wdth' 62"
rounded:
  xs: "2px"
  sm: "4px"
  md: "6px"
  full: "999px"
spacing:
  base: "4px"
  shelf: "248px"
  rail: "56px"
  player: "76px"
  row: "48px"
  subrow: "36px"
components:
  button-primary:
    backgroundColor: "{colors.bone-100}"
    textColor: "{colors.oxide-950}"
    rounded: "{rounded.sm}"
    padding: "0 10px"
    height: "28px"
  button-default:
    backgroundColor: "transparent"
    textColor: "{colors.bone-100}"
    rounded: "{rounded.sm}"
    padding: "0 10px"
    height: "28px"
  button-default-hover:
    backgroundColor: "{colors.oxide-850}"
  button-ghost:
    backgroundColor: "transparent"
    textColor: "{colors.bone-300}"
    rounded: "{rounded.sm}"
    padding: "0 10px"
    height: "28px"
  button-danger:
    backgroundColor: "transparent"
    textColor: "{colors.leader-red}"
    rounded: "{rounded.sm}"
    padding: "0 10px"
    height: "28px"
  button-large:
    padding: "0 16px"
    height: "36px"
  icon-button:
    textColor: "{colors.bone-300}"
    rounded: "{rounded.sm}"
    size: "28px"
  icon-button-hover:
    backgroundColor: "{colors.oxide-850}"
    textColor: "{colors.bone-100}"
  preset-chip:
    textColor: "{colors.bone-300}"
    typography: "{typography.meta}"
    rounded: "{rounded.xs}"
    padding: "0 10px"
    height: "26px"
  preset-chip-selected:
    backgroundColor: "{colors.bone-100}"
    textColor: "{colors.oxide-950}"
  preset-chip-disabled:
    textColor: "{colors.bone-700}"
  search-field:
    backgroundColor: "{colors.oxide-850}"
    textColor: "{colors.bone-100}"
    typography: "{typography.title}"
    rounded: "{rounded.sm}"
    padding: "0 8px 0 12px"
    height: "40px"
  label-badge:
    textColor: "{colors.bone-300}"
    typography: "{typography.meta}"
    rounded: "{rounded.xs}"
    padding: "0 6px"
    height: "20px"
  vibe-match-pill:
    backgroundColor: "{colors.oxide-850}"
    textColor: "{colors.bone-100}"
    rounded: "{rounded.full}"
    width: "64px"
    height: "20px"
  result-row:
    backgroundColor: "{colors.oxide-950}"
    textColor: "{colors.bone-100}"
    typography: "{typography.body}"
    height: "{spacing.row}"
  result-row-hover:
    backgroundColor: "{colors.oxide-900}"
  result-row-playing:
    backgroundColor: "{colors.oxide-850}"
  result-row-expanded:
    backgroundColor: "{colors.oxide-900}"
  sub-row:
    backgroundColor: "{colors.oxide-900}"
    textColor: "{colors.bone-300}"
    height: "{spacing.subrow}"
  player-bar:
    backgroundColor: "{colors.oxide-900}"
    height: "{spacing.player}"
  shelf:
    backgroundColor: "{colors.oxide-900}"
    width: "{spacing.shelf}"
---

# Design System: VibeCheck

Tokens live in `src/styles/theme.css` (Tailwind 4 `@theme`, imported by `src/index.css` after `@import "tailwindcss"`).
Use them by their Tailwind names. **Tailwind's default colour palette and text scale are removed on purpose**
(`--color-*: initial; --text-*: initial`): `bg-gray-900` or `text-sm` will not exist. Only the tokens below do.
Owner-facing alternates: [DIRECTIONS.md](DIRECTIONS.md). Product record: [PRODUCT.md](PRODUCT.md).

## Overview

**Creative North Star: "The Tape-Box Shelf"**

VibeCheck is the archive shelf of a studio tape library, not a streaming app. Every result is filed like a labelled
tape box: a printed caption grid, a written entry (Pack › Song), hand-marked edit points in grease pencil, and
leader-tape colours for state. Mode is **Operate**: a dense, keyboard-first work surface that a sound editor keeps
open beside a DAW, where hierarchy comes from width, weight and rules rather than size jumps or containers.

The ground is ferric-oxide brown-black; panels are box-board umber; text is label-card bone. Regions are divided by
hairline rules, never boxed into cards. There are no glows and no gradients. One reserved ink, grease-pencil yellow,
marks "the spot".

**Key Characteristics:**
- Oxide grounds, bone ink, one reserved grease-pencil ink, three leader-tape state inks.
- One variable family (Archivo) in two widths: condensed caps for printed captions, normal width for data.
- 1 CSS px hairline rules between every region and row; shadow only on things that float.
- Fixed column grids: state restyles a row, never moves it.
- Signature: the splice strip in the player.

## Colors

Warm, low-chroma oxide and bone, with saturated ink held back for meaning only.

All hex values are the sRGB rendering of the canonical `oklch()` values in `theme.css`. Contrast is measured on
`oxide-950`.

### Primary
- **Label-card Bone** (`bone-100`, contrast 16.2): primary text, primary button and selected chip fill, focus ring, caret.

### Secondary
- **Grease-pencil Mark** (`mark`, 12.6): now playing (rank and play icon of the playing row), the playhead, the best-window tick and bar, the "Jump to best" crosshair. `mark-ink` is the text colour on a mark fill.

### Tertiary (leader-tape state inks)
- **Green Leader** (`leader-green`, 9.5): ready, online, verified.
- **Red Leader** (`leader-red`, 6.2): corrupt, error, scan errors, danger buttons.
- **Amber Leader** (`leader-amber`, 10.1): in progress only: downloading, verifying, scanning, preparing pack, progress bars.

### Neutral
- **Oxide 950** (`bg-oxide-950`): app ground, results table, sticky table head.
- **Oxide 900** (`bg-oxide-900`): shelf (sidebar), player, banner, drawer, row hover, expanded row and its sub-rows.
- **Oxide 850** (`bg-oxide-850`): playing row, control hover, input and search fill, pill track.
- **Oxide 800** (`bg-oxide-800`): selected nav item, pressed, open menu, tooltip/toast fill, switch track (off).
- **Rule** (`border-rule`): the hairline between regions and rows.
- **Rule Strong** (`border-rule-strong`): table-head rule, badge/chip/filter outlines, drawer edge, scrollbar thumb.
- **Bone 300** (`text-bone-300`, 10.3): secondary text, icons, kind/time columns.
- **Bone 500** (`text-bone-500`, 6.2): captions, meta lines, offline rows.
- **Bone 700** (`text-bone-700`, 3.5): disabled text and control borders only. Never readable content.

### Named Rules
**The One Spot Rule.** `mark` means "the spot": now playing, playhead, best window. Nothing else: not the caret, not text selection, not focus, not hover, not a brand accent.

**The Leader Tape Rule.** Green = ready/online, red = corrupt/error, amber = in progress, and only those. State inks are never decorative.

**The Never-By-Colour-Alone Rule.** Every state ink travels with an icon or a word (offline rows carry the Unplug icon and an "Offline" tag as well as dimming; model states carry an icon and a label).

## Typography

**Family:** Archivo variable (wdth 62–125, wght 100–900), bundled in `src/styles/fonts/` as latin and latin-ext woff2 (SIL OFL 1.1, `OFL.txt`). `font-sans` = Archivo, then Segoe UI Variable Text, Segoe UI, system-ui. `font-display: block`, `font-synthesis: none`.

**Character:** one family, a short whole-pixel scale; hierarchy comes from width and weight, not from size jumps.

### Hierarchy
| Tailwind | Size / line | Weight | Use |
|---|---|---|---|
| `text-display` | 24 / 30 | 600 | Setup screen h1 only |
| `text-heading` | 18 / 24 | 600 | Page h1 (Settings) |
| `text-title` | 15 / 20 | 500–600 | Search query text, drawer h2, empty-state lead |
| `text-body` | 13 / 20 | 400; 500 titles; 600 now-playing title | Default; row titles, buttons |
| `text-meta` | 12 / 16 | 400–500 | Meta lines, chips, filters, help text, time readouts |
| `text-caption` | 11 / 16 | 600 | Printed field captions (below) |

**Caption** (`text-caption font-stretch-condensed uppercase tracking-caption font-semibold text-bone-500`): 11 px, wdth 75 %, wght 600, tracking .06em, uppercase. Used for table heads, form section names, the Library section, the Version / Loop of Main and Kind fields on sub-rows, the Offline tag, and the pack half of the label badge.

**Wordmark:** VIBECHECK at 18 px, wdth 62 % (`font-stretch-[62%]`; Tailwind's `ultra-condensed` is 50 %, so use the arbitrary value), wght 800, `tracking-mark` (.12em), uppercase, beside the tape-reel mark. Nowhere else.

### Named Rules
**The Tabular Rule.** Every number (durations, counts, sizes, percentages, ranks, Vibe Match) uses tabular figures (`tabular-nums`; the base layer applies it to `time`, `data`, `td`, `th`, `progress`, `meter`, `output`).

**The Printed Field Rule.** Condensed caps label a field; normal width carries the entry. Captions never become headings or decoration above headings.

## Layout

4 px base (Tailwind's default spacing, `p-1` = 4 px, is kept). Layout constants are spacing tokens:

| Token | Value | Where |
|---|---|---|
| `w-shelf` | 248 | Sidebar at window ≥ 1024 px |
| `w-rail` | 56 | Collapsed sidebar < 1024 px (shelf, page and drawer heads are also 56 px) |
| `h-player` | 76 | Bottom player, spans the full window |
| `h-row` | 48 | Result row |
| `h-subrow` | 36 | Version / take row |

- App grid: `shelf | work` columns over a `1fr | player` row.
- Search band: 40 px field inside a 52 px band (12 px top padding, 20 px sides); preset chips row 44 px below; toolbar 44 px (segmented control, filters, summary).
- Results column grid: `40px 36px minmax(0,1fr) 64px 52px 52px 84px 104px` (rank, play, title + label, kind, time, best, Vibe Match, versions), 8 px column gap, padding `0 20px 0 12px`. Table head 32 px.
- Player grid: `300px | 1fr | 312px`, 24 px gap.
- Settings: 140 px section index, form ≤ 760 px, each section `180px | 1fr`. Setup: 720 px column, help text ≤ 62ch.

### Responsive (window < 1024 px)
The one breakpoint is Tailwind's default `lg` (64rem = 1024 px). Build narrow-first: base classes are the rail layout, `lg:` adds the wide shelf.

- Shelf collapses to the 56 px icon rail: labels hide; root and nav icons show count badges and, on scanning roots, an amber spinner.
- Results drop Rank, Kind and Best: grid becomes `36px 1fr 44px 76px 92px`. Rank is implied by order; Kind stays visible via the Music/SFX filter and the pack name; Best stays one click away via "Jump to best" in the player.
- Preset chips beyond the third and the Pack/Folder filters hide.
- Player becomes `200px | 1fr | auto`: button labels ("Best 1:40", "Drag out") and the volume slider hide (the volume icon, Reveal, Extract to… and From start icons stay; Best and the drag grip become icon-only); the label badge truncates the pack half only, never the song.
- Verified down to 800 × 560 (`mocks/png/workspace-min-800x560.png`).

## Elevation & Depth

Flat by default. Regions and rows are separated by 1 CSS px `rule` hairlines (1 CSS px, not a device pixel: WebView2 at 125–200 % scaling has no reliable device-pixel rule). Tonal steps (oxide 950 → 800) carry hover, selection and panels.

### Shadow Vocabulary
- **Float** (`shadow-float`: `0 12px 32px -8px oklch(0.08 0.01 50 / .7), 0 2px 6px oklch(0.08 0.01 50 / .5)`): menus, the scan-errors drawer, toasts, tooltips. Nothing else.

### Named Rules
**The Rules-Not-Cards Rule.** Regions are divided by hairline rules, never boxed as cards. If it does not float, it has no shadow.

## Shapes

Box-board corners: `rounded-xs` 2 px (chips, label badges, kbd, tags, code), `rounded-sm` 4 px (buttons, icon buttons, inputs, search, nav items, roots), `rounded-md` 6 px (tooltip, toast, menu, drawer). `rounded-full` only for the switch and the Vibe Match pill (plus the player's round play button and the volume thumb, as physical controls). Dashed border appears once: the "Drag out" grip, signalling a drag source.

## Components

Icons are Lucide at 16 px (14 px inside dense rows and buttons), stroke 1.75, `aria-hidden` with a text label or title.

### Buttons
- **Shape:** 28 px high, 10 px sides, `rounded-sm`, `text-body` 500, 6 px icon gap. Large: 36 px, 16 px sides.
- **Primary:** bone-100 fill, oxide-950 text. One per view.
- **Default:** transparent, 1 px bone-700 border; hover bone-300 border + oxide-850 fill.
- **Ghost:** no border, bone-300 text; hover oxide-850 fill, bone-100 text.
- **Danger:** leader-red text, leader-red 60 % border (Corrupt — click to re-download).
- **Disabled:** bone-700 text, rule-strong border, `cursor: not-allowed`.
- **Icon button:** 28 px square, bone-300; hover oxide-850, bone-100.
- **Focus:** global `:focus-visible` ring, 2 px bone-100, offset 2.

### Switch, segmented control, filters
- **Switch:** 28 × 16 track, full round. Off: oxide-800 track, bone-700 border, bone-500 knob. On: bone-100 track, oxide-950 knob moved 12 px over `duration-quick`.
- **Segmented control** (All / Music / SFX): 28 px, bone-700 border, 2 px inset; selected segment oxide-800 with a rule-strong inset line and bone-100 text.
- **Filter button:** 28 px, rule-strong border, meta text; value in bone-100 500.

### Preset chips
26 px, `rounded-xs`, rule-strong outline, meta bone-300. Hover bone-500 outline, bone-100 text. Selected: bone-100 fill, oxide-950 text 500. Disabled (no text encoder): bone-700 text, rule border.

### Search field
40 px, oxide-850 fill, bone-700 border (bone-300 when focused), `text-title` 500 query, kbd hint as a 2 px outlined condensed caps key.

### Pack › Song label badge
20 px, `rounded-xs`, rule-strong outline: optional archive icon, the pack in condensed caps bone-500, a bone-700 `›`, the song in meta bone-300. In narrow windows only the pack half truncates.

### Vibe Match pill
64 × 20, full round, oxide-850 track, rule-strong border, a bone 17 % fill to the match width, tabular 12 px 600 percentage. Its tooltip gives the raw cosine and the scope ("85% Vibe Match · raw cosine 0.394 / Scaled within these 128 results"). Playing row: bone-500 border. Offline: bone-500 text, rule border, 7 % fill.

### Result row
48 px on the fixed grid with a rule underline. States restyle, never move:
- **Default:** title body 500, meta line (label badge, tags) in meta bone-500.
- **Hover:** oxide-900; play button gets oxide-800; row actions (More like this, Star, Reveal) appear over the title's right edge.
- **Playing:** oxide-850; rank and play icon in `mark`.
- **Expanded:** oxide-900, underline removed; versions button stays lit (oxide-800).
- **Offline:** title, kind, time and pill drop to bone-500, play icon bone-500; the meta line carries the Unplug icon and drive name; a toast ("Connect SFX Archive to play") explains on play.

### Version / take sub-row
36 px, oxide-900, on the same grid with a rule-strong spine down the play column. Shows the song + version name in bone-300 with a caption (**Version** or **Loop of Main**), the parent's **Kind** as a caption, the duration, a Reveal icon button and a "Drag" grip. Last sub-row restores the rule underline.

### Splice strip (signature)
The player timeline drawn as the track's 10-second windows spliced end to end.
- One segment per stored window, **positioned and sized by `start_sec` / `len_sec` over the track duration** (not equal-width flex): a 10 s window on a 10 s stride tiles end to end, the 24-window cap leaves gaps or stretches segments, and a clip of 15 s or less is a single segment across the whole strip. Each segment is 1 px narrower than its span (the splice), 1 px radius, in a 34 px strip. A version borrows its Main's strip only when it is as long as the Main (±1.5 s); otherwise, and for a track with no scores, the strip is a plain scrubber (4 px rule-strong track, bone-300 fill, same playhead).
- Segment height `5px + 17px × s` and ink `bone / (0.16 + 0.34 × s)` both encode that window's match `s` (0–1). Played segments ink up to `bone / (0.34 + 0.5 × s)`.
- Best window: a `mark` tick (10 × 6 downward triangle) above and a 2 px `mark` bar 4 px below the segment.
- Playhead: 2 px `mark` line.
- **Motion:** the one authored moment. On "Jump to best" the playhead glides to the tick over `duration-panel` with `ease-out-expo`. (Static mocks show the end state; VC-15+ implements the glide.)

### Player bar
76 px, oxide-900, top rule. Left: star (filled bone-100 when shortlisted), title 600 and label badge. Centre: 36 px round bone-100 play button with prev / next and **From start** (rotate-ccw icon) beside it, then start time, splice strip, end time. Right: "Best 1:40" ghost button with a `mark` crosshair, volume icon + 72 px slider, Reveal, **Extract to…** (download icon, folder picker, permanent copy), the dashed "Drag out" grip. While a zipped pack is preparing, the centre shows an amber Archive icon, a progress bar, percentage and Cancel, and "Jump to best" is disabled. Prev / next skip offline rows. Keys (outside inputs and focused buttons): Space play/pause, Left / Right seek 5 s, N / P next / previous.

### Shelf (sidebar)
oxide-900, right rule. 56 px head with the reel mark and wordmark. Nav items 32 px, `rounded-sm`, bone-300; current item oxide-800, bone-100; counts tabular bone-500 (Scan errors count in leader-red 600).
- **Library roots:** name (500), tabular count, and a meta second line (volume label · path). Hover: oxide-850 with Rescan and Remove icon buttons replacing the count. Offline: bone-500, Unplug icon, an "Offline" caption tag and "Connect drive F:". Scanning: amber spinner, "Scanning · path", `done / total` count and a 2 px amber bar.
- **Scan section:** a ruled block of tabular key/value lines (errors in leader-red) and the current file in meta bone-500.

### Scan-errors drawer
540 px from the right edge, oxide-900, rule-strong left edge, `shadow-float`. 56 px head (red TriangleAlert, h2 `text-title`, count). Each error: reason in bone-100 500, path in meta bone-500 with the archive part in bone-300, Copy path and Reveal icon buttons. Footer: Rescan (default) and Copy list (ghost).

### Banner and toast
- **Banner:** full-width under the search head, min 40 px, oxide-900, rule underline, meta bone-300; amber spinner for in-progress (indexing), red CircleAlert for blocking (missing model, whole banner is the button with a chevron).
- **Toast:** bottom-right, oxide-800, rule-strong border, `rounded-md`, `shadow-float`, icon + message + dismiss.
- **Tooltip:** oxide-800, rule-strong border, `rounded-md`, `shadow-float`, meta bone-300 with the key value in bone-100 600.

### Model table
Columns `1fr | 92px | 252px` (140 px status inside Settings), rule-strong top, ≥ 56 px rows. States, each icon + word:
Missing (Download, bone-500) · Downloading (Download, amber, %, 2 px bar, tabular "of / MB/s" line) · Verifying (spinner, amber) · Ready (CircleCheck, green) · Corrupt (danger button "Corrupt — click to re-download") · Needs access (Lock, bone-100, with an inset token form on a bone-500 left rule).

### Settings form
56 px page head with `text-heading` h1, 140 px section index (current: oxide-850), sections as `caption | fields` separated by rules. Fields: label 500, control, help in meta bone-500 ≤ 62ch. Select and text input 32 px, oxide-850, bone-700 border; focused input bone-300 border plus 1 px bone-300 ring. Code paths in a 2 px rule-outlined oxide-900 box.

### Motion grammar

Motion signals state changes only, starting from a default that is already visible. Ease: `ease-out-expo` (`cubic-bezier(0.16, 1, 0.3, 1)`); `ease-standard` (`cubic-bezier(0.2, 0, 0, 1)`) is available for symmetric changes.

| Token | Value | For |
|---|---|---|
| `duration-quick` | 120 ms | hover, press, toggle |
| `duration-state` | 180 ms | expand versions, chip select, row state |
| `duration-panel` | 240 ms | drawer, toast, the playhead glide to best |

No page-load choreography and no staggered reveals. `prefers-reduced-motion: reduce` zeroes all transition and animation durations (base layer).

## Do's and Don'ts

### Do:
- **Do** use only the tokens in `theme.css` by their Tailwind names (`bg-oxide-950`, `text-bone-500`, `text-caption`, `font-stretch-condensed`, `rounded-xs`, `h-row`; motion via `var(--duration-state)` / `var(--ease-out-expo)`).
- **Do** divide regions with 1 CSS px `rule` hairlines and step oxide tones for hover and selection.
- **Do** pair every state ink with an icon or a word.
- **Do** keep columns fixed; a state change restyles a row without moving it.
- **Do** use tabular figures for every number.
- **Do** keep browser surfaces as set in the base layer: caret bone-100, selection bone at 22 %, focus ring 2 px bone-100 offset 2, scrollbar thumb rule-strong on transparent.
- **Do** ship fonts and icons bundled; nothing is fetched at runtime.
- **Do** keep React to rendering state and sending intents (Backend-only rule): ranking, Vibe Match scaling, best-window choice, path handling and state derivation come from Rust.

### Don't:
- **Don't** use `mark` for the caret, selection, focus, hover, links or branding.
- **Don't** use amber for anything that is not in progress, or green/red outside ready/online and corrupt/error.
- **Don't** use `bone-700` for readable text; it is disabled text and borders only.
- **Don't** box regions as cards, add glows or gradients, or put a shadow on anything that does not float.
- **Don't** round beyond 6 px, except the switch and the Vibe Match pill.
- **Don't** draw a waveform on result rows; the splice strip lives in the player.
- **Don't** use condensed caps as kickers or eyebrows above headings.
- **Don't** add page-load animation.

## Mocks

Static mocks are generated from `theme.css`, Archivo and Lucide by `docs/design/tools/build-mocks.mjs`. From the repo
root: `node docs/design/tools/build-mocks.mjs`, then `sh docs/design/tools/shoot-mocks.sh` (headless Edge, 2×) to
refresh `docs/design/mocks/png/`. All track, pack, file and drive names in the mocks are synthetic.
