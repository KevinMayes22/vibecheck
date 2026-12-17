import { create } from "zustand";
import { commands } from "./bindings";
import type {
  FiltersDto,
  LibraryChange,
  KindFilterDto,
  PackDto,
  ResultRowDto,
  RootDto,
  SearchResponseDto,
  ShortlistEntryDto,
  TrackKindDto,
} from "./bindings";
import { describe } from "./store";
import { useToastStore } from "./toast";

/** The preset chips (PLAN §5). */
export const PRESETS = [
  "Summery upbeat acoustic",
  "Rainy day in a graveyard",
  "Tense sci-fi synth pulse",
  "Cozy lo-fi coffee shop",
  "Epic orchestral boss battle",
] as const;

/** How many rows to ask for. */
export const TOP_K = 100;
/** Filter changes re-run an active search after this pause; Enter and chips search at once. */
export const FILTER_DEBOUNCE_MS = 250;

/** Duration presets: only a mapping of labels to the bounds the backend filters by. */
export const DURATIONS = [
  { id: "any", label: "Any", min: null, max: null },
  { id: "short", label: "Under 10 s", min: null, max: 10 },
  { id: "medium", label: "10 s – 1 min", min: 10, max: 60 },
  { id: "long", label: "1 – 3 min", min: 60, max: 180 },
  { id: "full", label: "Over 3 min", min: 180, max: null },
] as const;
export type DurationId = (typeof DURATIONS)[number]["id"];

/**
 * What a row action asks the player (`player-store.ts`) to do. Latest one wins; `seq` makes repeats distinguishable.
 * Drag-out is not an intent: the drag handle starts it itself from pointer-down (`drag.ts`).
 */
export interface PlayerIntent {
  seq: number;
  action: "play" | "pause" | "reveal";
  audioId: number;
  groupId: number;
  /** The result set the row came from (`window_scores` needs it); null when not from a search. */
  searchId: number | null;
  /** Where to start (best window) for `play`; null = from the start. */
  startSec: number | null;
  /** The list the row came from: previous / next walk that list. */
  source: RowSource;
}

/** Which list a row is in. */
export type RowSource = "results" | "shortlist";

export type SearchMode = { type: "vibe" } | { type: "similar"; groupId: number; name: string };

/**
 * A shortlist entry shown with the results row component. It has no rank or match; its members (versions, takes) and
 * the best window against the latest search come from the backend.
 */
export function shortlistRow(e: ShortlistEntryDto): ResultRowDto {
  return {
    rank: 0,
    group_id: e.group_id,
    group_type: e.group_type,
    name: e.name,
    pack: e.pack,
    kind: e.kind,
    audio_id: e.audio_id,
    label: e.label,
    duration_sec: e.duration_sec,
    title: e.title,
    artist: e.artist,
    album: e.album,
    bpm: e.bpm,
    cosine: null,
    match_percent: null,
    best_start_sec: e.best_start_sec ?? null,
    online: e.online,
    volume_label: e.volume_label,
    starred: true,
    members: e.members,
  };
}

interface SearchState {
  query: string;
  tagText: string;
  kind: KindFilterDto;
  duration: DurationId;
  pack: string | null;
  rootId: number | null;
  onlineOnly: boolean;
  mode: SearchMode;

  response: SearchResponseDto | null;
  loading: boolean;
  error: string | null;
  /** Group ids with the version / take rows open. */
  expanded: number[];
  /** Keyboard cursor into `response.rows`; -1 = none. */
  activeIndex: number;
  /** Keyboard cursor into the shortlist; -1 = none. */
  shortlistIndex: number;

  packs: PackDto[];
  roots: RootDto[];
  /** The shortlist, most recently starred first (the sidebar count is its length). */
  shortlist: ShortlistEntryDto[];

  /** Audio the player is playing or about to play (null when paused or stopped). The player keeps it true. */
  playing: { audioId: number; groupId: number } | null;
  intent: PlayerIntent | null;

  setQuery: (query: string) => void;
  setShortlistActive: (index: number) => void;
  moveShortlistActive: (delta: number) => void;
  setTagText: (text: string) => void;
  setKind: (kind: KindFilterDto) => void;
  setDuration: (duration: DurationId) => void;
  setPack: (pack: string | null) => void;
  setRoot: (rootId: number | null) => void;
  setOnlineOnly: (on: boolean) => void;
  /** Enter / chip click: search now. */
  submit: (query?: string) => void;
  moreLikeThis: (row: ResultRowDto) => void;
  clearSimilar: () => void;
  refreshLists: () => Promise<void>;
  refreshShortlist: () => Promise<void>;
  /** The row for a group: from the list it was played from (`source`), else the other one. */
  rowForGroup: (groupId: number, source?: RowSource) => ResultRowDto | undefined;
  /** The library changed (scan, pack override, roots): refresh lists and quietly re-run the current search. */
  libraryChanged: (reason?: LibraryChange) => void;
  toggleExpanded: (groupId: number) => void;
  setActive: (index: number) => void;
  moveActive: (delta: number) => void;
  /** Play or pause (toggle) one audio. Offline audio shows the "Connect {drive} to play" toast instead. */
  play: (row: ResultRowDto, audioId: number, startSec: number | null, source?: RowSource) => void;
  reveal: (row: ResultRowDto, audioId: number, source?: RowSource) => void;
  toggleStar: (row: ResultRowDto) => void;
  overridePack: (pack: string, kind: TrackKindDto | null) => Promise<void>;
}

/** True once there is something to refresh when a filter changes. */
function hasActiveSearch(s: Pick<SearchState, "response" | "mode">): boolean {
  return s.response !== null || s.mode.type === "similar";
}

export function buildFilters(s: Pick<SearchState, "kind" | "duration" | "pack" | "rootId" | "onlineOnly">): FiltersDto {
  const d = DURATIONS.find((x) => x.id === s.duration) ?? DURATIONS[0];
  return {
    min_duration_sec: d.min,
    max_duration_sec: d.max,
    root_ids: s.rootId === null ? null : [s.rootId],
    packs: s.pack === null ? null : [s.pack],
    kind: s.kind,
    online_only: s.onlineOnly,
  };
}

function isSuperseded(error: unknown): boolean {
  return typeof error === "object" && error !== null && "kind" in error && error.kind === "superseded";
}

export const useSearchStore = create<SearchState>((set, get) => {
  let timer: ReturnType<typeof setTimeout> | null = null;
  /** The pending re-run is a background refresh (library news), not the user's own change. */
  let timerQuiet = false;
  let requestSeq = 0;
  let intentSeq = 0;

  const cancelTimer = () => {
    if (timer !== null) clearTimeout(timer);
    timer = null;
  };
  const schedule = (ms: number, quiet = false) => {
    // A change the user made is never downgraded to a quiet refresh by library news arriving after it.
    const isQuiet = quiet && (timer === null || timerQuiet);
    cancelTimer();
    timerQuiet = isQuiet;
    timer = setTimeout(() => {
      timer = null;
      void run(isQuiet);
    }, ms);
  };
  /** Re-runs after a filter change, only when a search is already on screen. */
  const refilter = () => {
    if (hasActiveSearch(get())) schedule(FILTER_DEBOUNCE_MS);
  };

  /** One check at click time (the drive may have come back since the search): never one per row. */
  const checkPlayable = async (audioId: number): Promise<{ online: boolean; label: string | null; error: string | null }> => {
    try {
      const r = await commands.checkLocationOnline(audioId);
      return { online: r.online, label: r.volume_label ?? null, error: null };
    } catch (error) {
      return { online: false, label: null, error: describe(error) };
    }
  };

  /**
   * Runs the search on screen. `quiet` is a background refresh (library news): no loading dim, the old results stay
   * if it fails, and the keyboard cursor stays on the same group instead of jumping to the top.
   */
  async function run(quiet = false) {
    const s = get();
    const filters = buildFilters(s);
    const tag_text = s.tagText.trim() === "" ? null : s.tagText.trim();
    let call: Promise<SearchResponseDto>;
    if (s.mode.type === "similar") {
      call = commands.moreLikeThis({ group_id: s.mode.groupId, audio_id: null, tag_text, filters, top_k: TOP_K });
    } else if (s.query.trim() !== "") {
      call = commands.search({ query: s.query.trim(), tag_text, filters, top_k: TOP_K });
    } else {
      return;
    }
    const mine = ++requestSeq;
    if (!quiet) set({ loading: true, error: null });
    try {
      const response = await call;
      if (mine !== requestSeq) return;
      set((cur) => {
        const keep = quiet ? cur.response?.rows[cur.activeIndex]?.group_id : undefined;
        const kept = keep === undefined ? -1 : response.rows.findIndex((r) => r.group_id === keep);
        return { response, loading: false, activeIndex: kept >= 0 ? kept : response.rows.length > 0 ? 0 : -1 };
      });
    } catch (error) {
      if (isSuperseded(error) || mine !== requestSeq) return;
      if (quiet) return;
      set({ loading: false, error: describe(error) });
    }
  }

  const refreshShortlist = async () => {
    try {
      const shortlist = await commands.shortlistList();
      set({ shortlist });
    } catch (error) {
      useToastStore.getState().show(describe(error), "error");
    }
  };

  const emit = (action: PlayerIntent["action"], row: ResultRowDto, audioId: number, startSec: number | null, source: RowSource) => {
    set({ intent: { seq: ++intentSeq, action, audioId, groupId: row.group_id, searchId: get().response?.search_id ?? null, startSec, source } });
  };

  return {
    query: "",
    tagText: "",
    kind: "all",
    duration: "any",
    pack: null,
    rootId: null,
    onlineOnly: false,
    mode: { type: "vibe" },
    response: null,
    loading: false,
    error: null,
    expanded: [],
    activeIndex: -1,
    shortlistIndex: -1,
    packs: [],
    roots: [],
    shortlist: [],
    playing: null,
    intent: null,

    setQuery: (query) => set({ query }),
    setTagText: (tagText) => {
      set({ tagText });
      refilter();
    },
    setKind: (kind) => {
      set({ kind });
      refilter();
    },
    setDuration: (duration) => {
      set({ duration });
      refilter();
    },
    setPack: (pack) => {
      set({ pack });
      refilter();
    },
    setRoot: (rootId) => {
      set({ rootId });
      refilter();
    },
    setOnlineOnly: (onlineOnly) => {
      set({ onlineOnly });
      refilter();
    },

    submit: (query) => {
      cancelTimer();
      const next = query ?? get().query;
      if (next.trim() === "") {
        // Nothing to search for (e.g. the box was emptied after "More like this"): clear what is on screen instead of
        // leaving the old results, and drop any search still in flight.
        requestSeq++;
        set({ query: next, mode: { type: "vibe" }, response: null, loading: false, error: null, activeIndex: -1, expanded: [] });
        return;
      }
      set({ query: next, mode: { type: "vibe" }, expanded: [] });
      void run();
    },

    moreLikeThis: (row) => {
      cancelTimer();
      // A version has no vectors; the row's own audio is the Main (or best take), which is what the backend uses.
      set({ mode: { type: "similar", groupId: row.group_id, name: row.name }, expanded: [] });
      void run();
    },

    clearSimilar: () => {
      cancelTimer();
      requestSeq++;
      set({ mode: { type: "vibe" }, response: null, loading: false, error: null, activeIndex: -1, expanded: [] });
      if (get().query.trim() !== "") void run();
    },

    refreshLists: async () => {
      try {
        const [packs, roots] = await Promise.all([commands.packsList(), commands.rootsList()]);
        set((s) => ({
          packs,
          roots,
          // A filter on a pack / folder that no longer exists would silently hide everything.
          pack: s.pack !== null && !packs.some((p) => p.pack === s.pack) ? null : s.pack,
          rootId: s.rootId !== null && !roots.some((r) => r.id === s.rootId) ? null : s.rootId,
        }));
      } catch {
        // Lists are optional decoration for the filters; the search itself reports real errors.
      }
    },

    libraryChanged: (reason) => {
      void get().refreshLists();
      void refreshShortlist();
      // A running scan reports now and then: refresh the results without dimming or moving the cursor.
      if (hasActiveSearch(get())) schedule(500, reason === "new_tracks");
    },

    refreshShortlist,

    rowForGroup: (groupId, source = "results") => {
      const s = get();
      const fromResults = () => s.response?.rows.find((r) => r.group_id === groupId);
      const fromShortlist = () => {
        const entry = s.shortlist.find((e) => e.group_id === groupId);
        return entry ? shortlistRow(entry) : undefined;
      };
      return source === "shortlist" ? (fromShortlist() ?? fromResults()) : (fromResults() ?? fromShortlist());
    },

    toggleExpanded: (groupId) =>
      set((s) => ({ expanded: s.expanded.includes(groupId) ? s.expanded.filter((g) => g !== groupId) : [...s.expanded, groupId] })),

    setActive: (activeIndex) => set({ activeIndex }),
    setShortlistActive: (shortlistIndex) => set({ shortlistIndex }),
    moveShortlistActive: (delta) =>
      set((s) => {
        const n = s.shortlist.length;
        if (n === 0) return {};
        return { shortlistIndex: Math.min(n - 1, Math.max(0, (s.shortlistIndex < 0 ? (delta > 0 ? -1 : n) : s.shortlistIndex) + delta)) };
      }),
    moveActive: (delta) =>
      set((s) => {
        const n = s.response?.rows.length ?? 0;
        if (n === 0) return {};
        return { activeIndex: Math.min(n - 1, Math.max(0, (s.activeIndex < 0 ? (delta > 0 ? -1 : n) : s.activeIndex) + delta)) };
      }),

    play: (row, audioId, startSec, source = "results") => {
      const playing = get().playing;
      if (playing?.audioId === audioId) {
        set({ playing: null });
        emit("pause", row, audioId, null, source);
        return;
      }
      const go = () => {
        set({ playing: { audioId, groupId: row.group_id } });
        emit("play", row, audioId, startSec, source);
      };
      if (row.online) return go();
      void checkPlayable(audioId).then(({ online, label, error }) => {
        if (online) return go();
        if (error !== null) return useToastStore.getState().show(error, "error");
        const member = row.members.find((m) => m.audio_id === audioId);
        useToastStore.getState().show(`Connect ${label ?? member?.volume_label ?? row.volume_label ?? "the drive"} to play`, "offline");
      });
    },
    reveal: (row, audioId, source = "results") => emit("reveal", row, audioId, null, source),

    toggleStar: (row) => {
      const next = !row.starred;
      const setStarred = (starred: boolean) =>
        set((s) =>
          s.response
            ? { response: { ...s.response, rows: s.response.rows.map((r) => (r.group_id === row.group_id ? { ...r, starred } : r)) } }
            : {},
        );
      setStarred(next);
      // Unstarring drops the entry from the shortlist at once; the refresh then makes the list match the backend.
      if (!next) set((s) => ({ shortlist: s.shortlist.filter((e) => e.group_id !== row.group_id) }));
      (next ? commands.star(row.group_id) : commands.unstar(row.group_id)).then(
        () => void refreshShortlist(),
        (error) => {
          setStarred(!next);
          useToastStore.getState().show(describe(error), "error");
          void refreshShortlist();
        },
      );
    },

    overridePack: async (pack, kind) => {
      try {
        await commands.packKindOverride(pack, kind);
      } catch (error) {
        useToastStore.getState().show(describe(error), "error");
        return;
      }
      await get().refreshLists();
      if (hasActiveSearch(get())) schedule(0);
    },
  };
});
