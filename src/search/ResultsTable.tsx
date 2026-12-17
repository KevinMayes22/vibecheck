import { useEffect, useId, useMemo, useRef, useState } from "react";
import type { KeyboardEvent, ReactNode } from "react";
import {
  Archive,
  AudioLines,
  ChevronDown,
  ChevronUp,
  FolderOpen,
  FolderPlus,
  LoaderCircle,
  Pause,
  Play,
  ScanSearch,
  Search,
  Star,
  Unplug,
} from "lucide-react";
import type { ResultRowDto, RowMemberDto, TrackKindDto } from "../bindings";
import { formatClock } from "../format";
import { Button } from "../components/Button";
import { DragGrip } from "../components/DragGrip";
import { useLibraryStore } from "../library-store";
import { shortlistRow, useSearchStore } from "../search-store";
import type { RowSource } from "../search-store";
import { CAPTION } from "../ui";

/** Wide: rank, play, title, kind, time, best, match, versions. Narrow (< 1024 px) drops rank, kind and best. */
const GRID =
  "grid items-center gap-x-2 grid-cols-[36px_minmax(0,1fr)_44px_76px_92px] pl-3 pr-5 lg:grid-cols-[40px_36px_minmax(0,1fr)_64px_52px_52px_84px_104px]";
const WIDE = "hidden lg:block";
const KIND_LABEL: Record<TrackKindDto, string> = { music: "Music", sfx: "SFX" };

const ICON_BUTTON =
  "grid size-7 flex-none cursor-pointer place-content-center rounded-sm text-bone-300 hover:bg-oxide-800 hover:text-bone-100 disabled:cursor-not-allowed disabled:text-bone-700";

/** A control inside a row is a tab stop only in the keyboard-cursor row (roving tabindex); the rest stay clickable. */
const tabStop = (rowActive: boolean) => (rowActive ? 0 : -1);

/** "+4 versions" for a song, "5 takes" for a take group; null for a single. */
function expanderLabel(row: ResultRowDto): string | null {
  if (row.group_type === "song") return row.members.length > 1 ? `+${row.members.length - 1} versions` : null;
  if (row.group_type === "takes") return row.members.length > 1 ? `${row.members.length} takes` : null;
  return null;
}

/** Caption beside a member's name; the backend says what the member is. */
function memberCaption(m: RowMemberDto): string {
  switch (m.role) {
    case "take":
      return m.is_best ? "Best take" : "Take";
    case "loop_of_main":
      return "Loop of Main";
    case "main":
      return "Main";
    case "version":
      return "Version";
  }
}

export function VibePill({ row, total, playing, rowActive = true }: { row: ResultRowDto; total: number; playing: boolean; rowActive?: boolean }) {
  const tipId = useId();
  if (row.match_percent === null) return <span className="text-center text-bone-500">—</span>;
  const pct = Math.round(row.match_percent);
  const cosine = row.cosine === null ? "n/a" : row.cosine.toFixed(3);
  const off = !row.online;
  return (
    <span
      className="group relative inline-block rounded-full"
      // Focusable so the raw cosine is not mouse-only; Escape dismisses the tip without moving focus away.
      tabIndex={tabStop(rowActive)}
      role="img"
      aria-label={`${pct}% Vibe Match`}
      aria-describedby={tipId}
      onClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        if (e.key === "Escape") (e.currentTarget as HTMLElement).blur();
      }}
    >
      <span
        className={`relative block h-5 w-16 overflow-hidden rounded-full border bg-oxide-850 ${
          off ? "border-rule" : playing ? "border-bone-500" : "border-rule-strong"
        }`}
      >
        <span aria-hidden className={`absolute inset-y-0 left-0 bg-bone-100 ${off ? "opacity-[0.07]" : "opacity-[0.17]"}`} style={{ width: `${Math.max(0, Math.min(100, row.match_percent))}%` }} />
        <data value={pct} className={`relative block text-center text-meta font-semibold leading-[18px] ${off ? "text-bone-500" : "text-bone-100"}`}>
          {pct}%
        </data>
      </span>
      <span
        id={tipId}
        role="tooltip"
        className="pointer-events-none absolute right-0 top-full z-20 mt-1 hidden whitespace-nowrap rounded-md border border-rule-strong bg-oxide-800 px-3 py-2 text-meta text-bone-300 shadow-float group-focus:block group-hover:block"
      >
        <b className="font-semibold text-bone-100">{pct}% Vibe Match</b> · raw cosine {cosine}
        <br />
        Scaled within these {total} results
      </span>
    </span>
  );
}

/** Pack › Song badge; clicking the pack half opens the Music / SFX override menu. */
function PackBadge({ row, showSong, rowActive }: { row: ResultRowDto; showSong: boolean; rowActive: boolean }) {
  const packs = useSearchStore((s) => s.packs);
  const overridePack = useSearchStore((s) => s.overridePack);
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLSpanElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const info = packs.find((p) => p.pack === row.pack);

  const items = () => Array.from(box.current?.querySelectorAll<HTMLButtonElement>("[role^=menuitem]:not(:disabled)") ?? []);
  // Opening moves focus into the menu (the checked choice, else the first); closing gives it back to the trigger.
  useEffect(() => {
    if (!open) return;
    const list = items();
    (list.find((b) => b.getAttribute("aria-checked") === "true") ?? list[0])?.focus();
  }, [open]);
  const closeToTrigger = () => {
    setOpen(false);
    trigger.current?.focus();
  };
  useEffect(() => {
    if (!open) return;
    const outside = (e: Event) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", outside);
    return () => document.removeEventListener("mousedown", outside);
  }, [open]);
  const onMenuKey = (e: KeyboardEvent<HTMLElement>) => {
    const list = items();
    const at = list.indexOf(document.activeElement as HTMLButtonElement);
    if (e.key === "ArrowDown") list[(at + 1) % list.length]?.focus();
    else if (e.key === "ArrowUp") list[(at - 1 + list.length) % list.length]?.focus();
    else if (e.key === "Home") list[0]?.focus();
    else if (e.key === "End") list[list.length - 1]?.focus();
    else if (e.key === "Escape") closeToTrigger();
    else if (e.key === "Tab") setOpen(false);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };

  const choose = (kind: TrackKindDto | null) => {
    closeToTrigger();
    void overridePack(row.pack, kind);
  };
  const item = "flex h-7 w-full cursor-pointer items-center justify-between gap-6 rounded-xs px-2 text-left text-meta text-bone-300 hover:bg-oxide-850 hover:text-bone-100";
  return (
    <span ref={box} className="relative inline-flex min-w-0 flex-none">
      <span className="flex h-5 min-w-0 items-center gap-1.5 rounded-xs border border-rule-strong px-1.5">
        <Archive aria-hidden size={12} strokeWidth={1.75} className="flex-none text-bone-500" />
        <button
          ref={trigger}
          type="button"
          tabIndex={tabStop(rowActive)}
          aria-haspopup="menu"
          aria-expanded={open}
          aria-label={`${row.pack}: set pack kind`}
          title="Set this pack to Music or SFX"
          onClick={(e) => {
            e.stopPropagation();
            setOpen(!open);
          }}
          onKeyDown={(e) => {
            if (e.key === "ArrowDown" && !open) {
              e.preventDefault();
              e.stopPropagation();
              setOpen(true);
            }
          }}
          className={`${CAPTION} min-w-0 max-w-[26ch] cursor-pointer truncate hover:text-bone-300`}
        >
          {row.pack}
        </button>
        {showSong && (
          <>
            <span aria-hidden className="text-bone-700">
              ›
            </span>
            <span className="min-w-0 truncate text-meta text-bone-300">{row.name}</span>
          </>
        )}
      </span>
      {open && (
        <span role="menu" aria-label="Pack kind" onKeyDown={onMenuKey} className="absolute left-0 top-full z-30 mt-1 grid min-w-44 gap-px rounded-md border border-rule-strong bg-oxide-800 p-1 shadow-float">
          {(["music", "sfx"] as const).map((k) => (
            <button key={k} type="button" role="menuitemradio" aria-checked={info?.overridden === true && info.kind === k} onClick={() => choose(k)} className={item}>
              Treat pack as {KIND_LABEL[k]}
              {info?.overridden === true && info.kind === k && <span className="text-bone-500">set</span>}
            </button>
          ))}
          <button type="button" role="menuitem" disabled={info?.overridden !== true} onClick={() => choose(null)} className={`${item} disabled:cursor-not-allowed disabled:text-bone-700`}>
            Back to automatic
          </button>
        </span>
      )}
    </span>
  );
}

function PlayButton({ playing, offline, label, rowActive, onClick }: { playing: boolean; offline: boolean; label: string; rowActive: boolean; onClick: () => void }) {
  const Icon = playing ? Pause : Play;
  return (
    <button
      type="button"
      tabIndex={tabStop(rowActive)}
      aria-label={`${playing ? "Pause" : "Play"} ${label}`}
      aria-pressed={playing}
      onClick={(e) => {
        e.stopPropagation();
        onClick();
      }}
      className={`grid size-7 cursor-pointer place-content-center justify-self-center rounded-sm hover:bg-oxide-800 ${
        playing ? "text-mark" : offline ? "text-bone-500" : "text-bone-100"
      }`}
    >
      <Icon aria-hidden size={18} strokeWidth={1.75} fill={playing ? "currentColor" : "none"} />
    </button>
  );
}

/** One group. The shortlist (`shortlist`) shows it without the rank, the match pill or "More like this". */
function ResultRow({ row, index, total, shortlist = false }: { row: ResultRowDto; index: number; total: number; shortlist?: boolean }) {
  const playingAudio = useSearchStore((s) => s.playing?.audioId ?? null);
  const active = useSearchStore((s) => (shortlist ? s.shortlistIndex === index : s.activeIndex === index));
  const source: RowSource = shortlist ? "shortlist" : "results";
  const expanded = useSearchStore((s) => s.expanded.includes(row.group_id));
  const { play, reveal, toggleStar, toggleExpanded, moreLikeThis, setActive, setShortlistActive } = useSearchStore.getState();
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (active) ref.current?.scrollIntoView?.({ block: "nearest" });
  }, [active]);

  const playing = playingAudio === row.audio_id;
  const offline = !row.online;
  const expander = expanderLabel(row);
  const isSong = row.group_type === "song";
  const title = isSong && row.label ? `${row.name} ${row.label}` : row.name;
  const best = row.members.find((m) => m.is_best);
  // A song lists only its versions: the Main is the row itself.
  const listed = isSong ? row.members.filter((m) => !m.embedded) : row.members;
  const tags = [row.artist, row.title && row.title !== row.name ? row.title : null].filter(Boolean).join(" — ");
  const bg = playing ? "bg-oxide-850" : expanded ? "bg-oxide-900" : active ? "bg-oxide-900" : "hover:bg-oxide-900";

  return (
    <div role="rowgroup" data-group={row.group_id}>
      <div
        ref={ref}
        id={`row-${row.group_id}`}
        role="row"
        aria-selected={active}
        aria-label={title}
        data-playing={playing || undefined}
        data-offline={offline || undefined}
        onClick={() => {
          (shortlist ? setShortlistActive : setActive)(index);
          play(row, row.audio_id, row.best_start_sec, source);
        }}
        className={`${GRID} group relative h-row cursor-pointer ${expanded ? "" : "border-b border-rule"} ${bg} ${active ? "shadow-[inset_2px_0_0_var(--color-bone-500)]" : ""}`}
      >
        <span role="gridcell" className={`${WIDE} flex justify-end pr-2 text-body tabular-nums ${playing ? "text-mark" : "text-bone-500"}`}>
          {playing ? <AudioLines aria-label="Playing" size={16} strokeWidth={1.75} /> : offline ? <Unplug aria-label="Offline" size={16} strokeWidth={1.75} /> : shortlist ? null : row.rank}
        </span>
        <span role="gridcell" className="contents">
          <PlayButton playing={playing} offline={offline} label={title} rowActive={active} onClick={() => play(row, row.audio_id, row.best_start_sec, source)} />
        </span>

        <div role="gridcell" className={`relative min-w-0 ${offline ? "text-bone-500" : "text-bone-100"}`}>
          <div className={`flex items-center gap-1.5 text-body font-medium ${playing ? "font-semibold" : ""}`}>
            <span className="truncate">{title}</span>
            {row.starred && <Star aria-label="In shortlist" size={12} strokeWidth={1.75} fill="currentColor" className="flex-none text-bone-300" />}
          </div>
          <div className="flex min-w-0 items-center gap-2 text-meta text-bone-500">
            {offline && (
              <span className="flex h-5 flex-none items-center gap-1.5 rounded-xs border border-rule-strong px-1.5">
                <Unplug aria-hidden size={12} strokeWidth={1.75} />
                <span className={CAPTION}>Offline</span>
                {row.volume_label && <span className="text-bone-300">{row.volume_label}</span>}
              </span>
            )}
            <PackBadge row={row} showSong={isSong} rowActive={active} />
            {tags && <span className="truncate">{tags}</span>}
            {row.bpm !== null && row.bpm !== undefined && <span className="flex-none tabular-nums">{Math.round(row.bpm)} BPM</span>}
            {row.group_type === "takes" && best && <span className="flex-none">Best take {best.label}</span>}
          </div>
          <div
            className={`absolute right-0 top-1/2 -translate-y-1/2 items-center gap-1 pl-2 ${active ? "flex" : "hidden group-focus-within:flex group-hover:flex"} ${playing ? "bg-oxide-850" : "bg-oxide-900"}`}
          >
            <RowActions
              row={row}
              title={title}
              offline={offline}
              rowActive={active}
              onMore={shortlist ? undefined : () => moreLikeThis(row)}
              onStar={() => toggleStar(row)}
              onReveal={() => reveal(row, row.audio_id, source)}
            />
          </div>
        </div>

        <span role="gridcell" className={`${CAPTION} ${WIDE} ${offline ? "" : "text-bone-300"}`}>
          {KIND_LABEL[row.kind]}
        </span>
        <data role="gridcell" value={row.duration_sec ?? ""} className={`text-right text-body tabular-nums ${offline ? "text-bone-500" : "text-bone-300"}`}>
          {formatClock(row.duration_sec)}
        </data>
        <data role="gridcell" value={row.best_start_sec ?? ""} className={`${WIDE} text-right text-body tabular-nums ${offline ? "text-bone-500" : "text-bone-300"}`}>
          {formatClock(row.best_start_sec)}
        </data>
        <span role="gridcell" className="flex justify-center">
          {!shortlist && <VibePill row={row} total={total} playing={playing} rowActive={active} />}
        </span>
        <span role="gridcell" className="flex justify-end">
          {expander && (
            <button
              type="button"
              tabIndex={tabStop(active)}
              aria-expanded={expanded}
              aria-label={`${expander}${expanded ? ", hide" : ", show"}`}
              onClick={(e) => {
                e.stopPropagation();
                toggleExpanded(row.group_id);
              }}
              className={`flex h-7 cursor-pointer items-center gap-1 whitespace-nowrap rounded-sm px-2 text-body hover:bg-oxide-800 ${expanded ? "bg-oxide-800 text-bone-100" : "text-bone-300"}`}
            >
              {expander}
              {expanded ? <ChevronUp aria-hidden size={14} strokeWidth={1.75} /> : <ChevronDown aria-hidden size={14} strokeWidth={1.75} />}
            </button>
          )}
        </span>
      </div>
      {expanded &&
        listed.map((m, i) => <MemberRow key={m.audio_id} row={row} member={m} last={i === listed.length - 1} rowActive={active} source={source} />)}
    </div>
  );
}

function RowActions({ row, title, offline, rowActive, onMore, onStar, onReveal }: { row: ResultRowDto; title: string; offline: boolean; rowActive: boolean; onMore?: () => void; onStar: () => void; onReveal: () => void }) {
  const tabIndex = tabStop(rowActive);
  const stop = (fn: () => void) => (e: { stopPropagation: () => void }) => {
    e.stopPropagation();
    fn();
  };
  return (
    <>
      {onMore && (
        <button type="button" tabIndex={tabIndex} aria-label={`More like ${row.name}`} title="More like this" onClick={stop(onMore)} className={ICON_BUTTON}>
          <ScanSearch aria-hidden size={16} strokeWidth={1.75} />
        </button>
      )}
      <button type="button" tabIndex={tabIndex} aria-label={row.starred ? `Remove ${row.name} from shortlist` : `Add ${row.name} to shortlist`} aria-pressed={row.starred} title="Shortlist" onClick={stop(onStar)} className={`${ICON_BUTTON} ${row.starred ? "text-bone-100" : ""}`}>
        <Star aria-hidden size={16} strokeWidth={1.75} fill={row.starred ? "currentColor" : "none"} />
      </button>
      <button type="button" tabIndex={tabIndex} aria-label={`Reveal ${row.name} in Explorer`} title="Reveal in Explorer" disabled={offline} onClick={stop(onReveal)} className={ICON_BUTTON}>
        <FolderOpen aria-hidden size={16} strokeWidth={1.75} />
      </button>
      <DragGrip audioId={row.audio_id} label={title} disabled={offline} />
    </>
  );
}

function MemberRow({ row, member, last, rowActive, source }: { row: ResultRowDto; member: RowMemberDto; last: boolean; rowActive: boolean; source: RowSource }) {
  const playing = useSearchStore((s) => s.playing?.audioId === member.audio_id);
  const { play, reveal } = useSearchStore.getState();
  const offline = !member.online;
  const name = `${row.name} ${member.label}`;
  return (
    <div role="row" aria-label={name} data-member={member.audio_id} data-playing={playing || undefined} className={`${GRID} h-subrow bg-oxide-900 ${last ? "border-b border-rule" : ""} ${playing ? "bg-oxide-850" : ""}`}>
      <span role="gridcell" className={WIDE} />
      <span role="gridcell" className="flex h-full items-center justify-center border-l border-rule-strong">
        <PlayButton playing={playing} offline={offline} label={name} rowActive={rowActive} onClick={() => play({ ...row, online: member.online }, member.audio_id, null, source)} />
      </span>
      <span role="gridcell" className={`flex min-w-0 items-center gap-2 text-body ${offline ? "text-bone-500" : "text-bone-300"}`}>
        <span className="truncate">{name}</span>
        <span className={`${CAPTION} flex-none`}>{memberCaption(member)}</span>
      </span>
      <span role="gridcell" className={`${CAPTION} ${WIDE}`}>
        {KIND_LABEL[row.kind]}
      </span>
      <data role="gridcell" value={member.duration_sec ?? ""} className="text-right text-body tabular-nums text-bone-300">
        {formatClock(member.duration_sec)}
      </data>
      <span role="gridcell" className={WIDE} />
      <span role="gridcell" />
      <span role="gridcell" className="flex items-center justify-end gap-1">
        <button type="button" tabIndex={tabStop(rowActive)} aria-label={`Reveal ${name} in Explorer`} title="Reveal in Explorer" disabled={offline} onClick={() => reveal(row, member.audio_id, source)} className={ICON_BUTTON}>
          <FolderOpen aria-hidden size={16} strokeWidth={1.75} />
        </button>
        <DragGrip audioId={member.audio_id} label={name} disabled={offline} text="Drag" />
      </span>
    </div>
  );
}

function Empty({ icon, lead, children }: { icon?: boolean; lead: string; children?: ReactNode }) {
  return (
    <div className="grid flex-1 place-content-center justify-items-center gap-2 px-6 text-center text-bone-500">
      {icon && <Search aria-hidden size={24} strokeWidth={1.5} />}
      <h2 className="m-0 text-title font-semibold text-bone-100">{lead}</h2>
      <div className="max-w-[52ch] text-body">{children}</div>
    </div>
  );
}

/** The column captions shared by the results and the shortlist (which has no Vibe match column). */
function ColumnHeads({ shortlist = false }: { shortlist?: boolean }) {
  return (
    <div role="row" className={`${GRID} h-8 flex-none border-b border-rule-strong bg-oxide-950 ${CAPTION}`}>
      <span role="columnheader" className={`${WIDE} text-right pr-2`}>
        {shortlist ? null : "#"}
      </span>
      <span role="columnheader">
        <span className="sr-only">Play</span>
      </span>
      <span role="columnheader">Title · Pack › Song</span>
      <span role="columnheader" className={WIDE}>
        Kind
      </span>
      <span role="columnheader" className="text-right">
        Time
      </span>
      <span role="columnheader" className={`${WIDE} text-right`}>
        Best
      </span>
      <span role="columnheader" className="text-center">
        {shortlist ? null : "Vibe match"}
      </span>
      <span role="columnheader">
        <span className="sr-only">Versions</span>
      </span>
    </div>
  );
}

/**
 * The keys of a rows grid (results and shortlist alike): Up / Down / Home / End move the cursor, Enter and Space play
 * the cursor row, Left / Right close and open its versions. The grid itself holds focus and points at the cursor row
 * with `aria-activedescendant`; the buttons inside the cursor row are the only ones in the tab order. Up / Down from
 * such a button moves the cursor and gives focus back to the grid.
 */
function gridKeys(rows: ResultRowDto[], source: RowSource) {
  return (e: KeyboardEvent<HTMLDivElement>) => {
    const s = useSearchStore.getState();
    const results = source === "results";
    const activeIndex = results ? s.activeIndex : s.shortlistIndex;
    const move = results ? s.moveActive : s.moveShortlistActive;
    const setActive = results ? s.setActive : s.setShortlistActive;
    if (e.target !== e.currentTarget) {
      // Keys on a button inside a row keep their own meaning, except Up / Down, which walk the rows.
      if ((e.key === "ArrowDown" || e.key === "ArrowUp") && (e.target as HTMLElement).closest("[role=row]")) {
        move(e.key === "ArrowDown" ? 1 : -1);
        e.currentTarget.focus();
        e.preventDefault();
      }
      return;
    }
    const row = rows[activeIndex];
    if (e.key === "ArrowDown") move(1);
    else if (e.key === "ArrowUp") move(-1);
    else if (e.key === "Home") setActive(rows.length > 0 ? 0 : -1);
    else if (e.key === "End") setActive(rows.length - 1);
    else if ((e.key === "Enter" || e.key === " ") && row) s.play(row, row.audio_id, row.best_start_sec, source);
    else if ((e.key === "ArrowRight" || e.key === "ArrowLeft") && row && row.members.length > 1) {
      const open = s.expanded.includes(row.group_id);
      if (open === (e.key === "ArrowLeft")) s.toggleExpanded(row.group_id);
    } else return;
    e.preventDefault();
  };
}

/** The shortlist (VC-19): starred groups, newest first (the backend's order), as the results rows without match. */
export function ShortlistTable() {
  const entries = useSearchStore((s) => s.shortlist);
  const activeIndex = useSearchStore((s) => s.shortlistIndex);
  const rows = useMemo(() => entries.map((e) => shortlistRow(e)), [entries]);
  if (rows.length === 0) {
    return (
      <Empty lead="Your shortlist is empty">
        Star a track in Search and it stays here, ready to audition.
      </Empty>
    );
  }
  return (
    <div
      role="grid"
      aria-label="Shortlist"
      aria-rowcount={rows.length + 1}
      aria-activedescendant={rows[activeIndex] ? `row-${rows[activeIndex].group_id}` : undefined}
      tabIndex={0}
      onKeyDown={gridKeys(rows, "shortlist")}
      className="flex min-h-0 flex-1 flex-col outline-offset-[-2px]"
    >
      <ColumnHeads shortlist />
      <div className="min-h-0 flex-1 overflow-y-auto">
        {rows.map((row, i) => (
          <ResultRow key={row.group_id} row={row} index={i} total={rows.length} shortlist />
        ))}
      </div>
    </div>
  );
}

export function ResultsTable({ off }: { off: "model" | "loading" | "failed" | null }) {
  const response = useSearchStore((s) => s.response);
  const loading = useSearchStore((s) => s.loading);
  const error = useSearchStore((s) => s.error);
  const query = useSearchStore((s) => s.query);
  const tagText = useSearchStore((s) => s.tagText);
  const mode = useSearchStore((s) => s.mode);
  const activeIndex = useSearchStore((s) => s.activeIndex);
  const submit = useSearchStore((s) => s.submit);
  const rootCount = useLibraryStore((s) => s.roots.length);
  const adding = useLibraryStore((s) => s.adding);
  const addFolder = useLibraryStore((s) => s.addFolder);

  const rows = response?.rows ?? [];

  const onKeyDown = gridKeys(rows, "results");

  if (off !== null && rows.length === 0) {
    if (off === "loading") {
      return (
        <Empty lead="Getting the search engine ready…">
          <span className="inline-flex items-center gap-2">
            <LoaderCircle aria-hidden size={16} strokeWidth={1.75} className="animate-spin text-leader-amber" />
            This takes a few seconds, longer for a big library.
          </span>
        </Empty>
      );
    }
    if (off === "failed") {
      return (
        <Empty lead="Search is off">
          The search engine could not start; the message above says why. Your shortlist and playback still work.
        </Empty>
      );
    }
    return (
      <Empty icon lead="Search is off until the model is downloaded">
        Download the CLAP model from the banner above. Your shortlist and playback still work.
      </Empty>
    );
  }
  if (error && rows.length === 0) {
    return (
      <Empty lead="The search did not run">
        <span role="alert">{error}</span>{" "}
        <button type="button" onClick={() => submit()} className="cursor-pointer text-bone-100 underline underline-offset-2">
          Try again
        </button>
      </Empty>
    );
  }
  if (!response) {
    if (loading) return <Empty lead="Searching…" />;
    const tagOnly = query.trim() === "" && tagText.trim() !== "";
    if (rootCount === 0 && !tagOnly) {
      return (
        <Empty icon lead="Your library is empty">
          <span className="grid justify-items-center gap-3">
            Add the folder or drive that holds your music and sound effects, and VibeCheck indexes it. Nothing in it is changed or moved.
            <Button variant="primary" large disabled={adding} onClick={() => void addFolder()}>
              <FolderPlus aria-hidden size={16} strokeWidth={1.75} />
              Add music folder…
            </Button>
          </span>
        </Empty>
      );
    }
    return (
      <Empty icon lead={tagOnly ? "Describe the sound to search" : "What should it sound like?"}>
        {tagOnly
          ? "Tag text only narrows a search; it cannot rank results. Describe the vibe in the search box above, then press Enter."
          : "Describe a sound or a mood, or pick an example above. Press Enter to search."}
      </Empty>
    );
  }
  if (rows.length === 0) {
    return (
      <Empty icon lead="Nothing matched">
        {mode.type === "similar" ? "No similar tracks pass the current filters." : "Try other words, or loosen the filters (kind, duration, pack, folder, online only)."}
      </Empty>
    );
  }

  return (
    <div
      role="grid"
      aria-label="Search results"
      aria-busy={loading}
      aria-rowcount={rows.length + 1}
      aria-activedescendant={rows[activeIndex] ? `row-${rows[activeIndex].group_id}` : undefined}
      tabIndex={0}
      onKeyDown={onKeyDown}
      className={`flex min-h-0 flex-1 flex-col outline-offset-[-2px] ${loading ? "opacity-70" : ""}`}
    >
      <ColumnHeads />
      <div className="min-h-0 flex-1 overflow-y-auto">
        {rows.map((row, i) => (
          <ResultRow key={row.group_id} row={row} index={i} total={rows.length} />
        ))}
      </div>
    </div>
  );
}
