import { create } from "zustand";
import { convertFileSrc } from "@tauri-apps/api/core";
import { commands, events } from "./bindings";
import type { PreparePackProgress, ResultRowDto, TrackKindDto, WindowScoreDto } from "./bindings";
import { shortlistRow, useSearchStore } from "./search-store";
import type { PlayerIntent, RowSource } from "./search-store";
import { describe } from "./store";
import { useToastStore } from "./toast";

/** Seconds the Left / Right keys (and the slider arrows) move. */
export const SEEK_STEP_SEC = 5;
const VOLUME_KEY = "vibecheck.volume";
const DEFAULT_VOLUME = 0.8;

/** What the player plays: one audio of a result row, plus what the bar shows about it. */
export interface PlayerTrack {
  /** The audio actually playing (the row's own, or one of its versions / takes). */
  audioId: number;
  groupId: number;
  /** The result set it was played from (`window_scores` needs it); null when not from a search. */
  searchId: number | null;
  /** The row's own audio (Main or best take): a version's splice strip comes from here. */
  rowAudioId: number;
  /** "Hollow Chapel Main". */
  title: string;
  name: string;
  pack: string;
  kind: TrackKindDto;
  /** The row's own audio's duration (a version may be shorter). */
  rowDurationSec: number | null;
  /** Where the row's best window starts (from the search), only when `audioId` is the row's own audio. */
  bestStartSec: number | null;
  starred: boolean;
  /** The list it was played from: previous / next walk that list. */
  source: RowSource;
}

/** The track a result row plays when `audioId` is chosen (the row's own audio, or one of its members). */
export function trackFromRow(row: ResultRowDto, audioId: number, searchId: number | null, source: RowSource = "results"): PlayerTrack {
  const own = audioId === row.audio_id;
  const member = row.members.find((m) => m.audio_id === audioId);
  const title = own ? (row.group_type === "song" && row.label ? `${row.name} ${row.label}` : row.name) : `${row.name} ${member?.label ?? ""}`.trim();
  return {
    audioId,
    groupId: row.group_id,
    searchId,
    rowAudioId: row.audio_id,
    title,
    name: row.name,
    pack: row.pack,
    kind: row.kind,
    rowDurationSec: row.duration_sec ?? null,
    bestStartSec: own ? row.best_start_sec : null,
    starred: row.starred,
    source,
  };
}

export type Phase = "idle" | "preparing" | "ready";

interface PlayerState {
  track: PlayerTrack | null;
  /** idle: nothing loaded; preparing: waiting for the file (and "Preparing pack…"); ready: the `<audio>` has it. */
  phase: Phase;
  /** Progress of the inner zip copy while the first play from a nested pack prepares it. */
  pack: { done: number; total: number } | null;
  paused: boolean;
  currentSec: number;
  durationSec: number | null;
  volume: number;
  muted: boolean;
  /** Match of each window of the playing track (or of its Main when the backend lent it); null = a plain scrubber. */
  windows: WindowScoreDto[] | null;
  /** Where the best window starts: the backend's pick for the strip, else the row's own best from the search. */
  bestStartSec: number | null;
  /** Bumped by "Best" so the strip glides the playhead there. */
  glide: number;
  /** "Extract to…" is running. */
  extracting: boolean;

  play: (track: PlayerTrack, startSec: number | null) => void;
  /** Play / pause the loaded track. */
  toggle: () => void;
  pause: () => void;
  seek: (sec: number) => void;
  seekBy: (delta: number) => void;
  jumpToBest: () => void;
  fromStart: () => void;
  /** Previous / next row of the list the track was played from (results, or the shortlist). */
  step: (delta: 1 | -1) => void;
  setVolume: (volume: number) => void;
  toggleMute: () => void;
  toggleStar: () => void;
  reveal: (audioId?: number) => void;
  extract: () => Promise<void>;
  /** Stops preparing the file (the backend stops copying the pack). */
  cancelPrepare: () => void;
  /** Forgets the loaded track (it left the library). */
  clear: () => void;
}

/** The one `<audio>`; created once so playback survives navigating between screens. */
const audio = new Audio();
audio.preload = "auto";

export function playerAudio(): HTMLAudioElement {
  return audio;
}

function loadVolume(): number {
  try {
    const stored = Number(window.localStorage.getItem(VOLUME_KEY));
    if (window.localStorage.getItem(VOLUME_KEY) !== null && Number.isFinite(stored)) return Math.min(1, Math.max(0, stored));
  } catch {
    // No storage (private mode): the default is fine.
  }
  return DEFAULT_VOLUME;
}

function saveVolume(volume: number) {
  try {
    window.localStorage.setItem(VOLUME_KEY, String(volume));
  } catch {
    // Not persisted; the slider still works for this session.
  }
}

/** A user-facing sentence for a failed playback / reveal / extract / drag command. */
export function explain(error: unknown): string {
  if (typeof error === "object" && error !== null && "kind" in error) {
    if (error.kind === "offline" && "volume_label" in error) return `Connect ${String(error.volume_label)} to play`;
    if (error.kind === "file_missing" && "path" in error) return `${String(error.path)} is not there any more. It may have been moved or deleted since the last scan.`;
    if (error.kind === "destination_in_library" && "path" in error) return `${String(error.path)} is inside a library folder; choose a folder outside your library.`;
  }
  return describe(error);
}

function report(error: unknown) {
  const offline = typeof error === "object" && error !== null && "kind" in error && error.kind === "offline";
  useToastStore.getState().show(explain(error), offline ? "offline" : "error");
}

/** Reveal / extract requests in flight, so "Preparing pack…" progress for them becomes one toast. */
const background = new Map<string, { notified: boolean }>();

export const usePlayerStore = create<PlayerState>((set, get) => {
  let requestSeq = 0;
  /** The request whose result may still start playback; any other finished request is stale. */
  let current: string | null = null;
  /** Where to seek once the file's metadata is in. */
  let pendingStart: number | null = null;
  const newRequest = (kind: string) => `${kind}-${++requestSeq}`;
  const setSearchPlaying = (track: PlayerTrack | null) =>
    useSearchStore.setState({ playing: track ? { audioId: track.audioId, groupId: track.groupId } : null });

  const startPlayback = () => {
    void audio.play().catch((error: unknown) => {
      // A newer load interrupts the play promise: that is not an error.
      if (error instanceof DOMException && error.name === "AbortError") return;
      report(error);
    });
  };

  const loadWindows = async (track: PlayerTrack, request: string) => {
    if (track.searchId === null) return;
    // The backend decides: the track's own windows, or the Main's when a version is as long as the Main.
    const strip = await commands.windowScores(track.searchId, track.audioId, track.rowAudioId).catch(() => null);
    if (current === request && strip) set({ windows: strip.windows, bestStartSec: strip.best_start_sec ?? track.bestStartSec });
  };

  const begin = (track: PlayerTrack, startSec: number | null) => {
    const request = newRequest("play");
    current = request;
    pendingStart = startSec;
    audio.pause();
    set({ track, phase: "preparing", pack: null, paused: true, currentSec: 0, durationSec: track.rowDurationSec, windows: null, bestStartSec: track.bestStartSec });
    setSearchPlaying(track);
    void loadWindows(track, request);
    commands.prepareAudio(request, track.audioId).then(
      (prepared) => {
        if (current !== request) return;
        set({ phase: "ready", pack: null });
        audio.src = convertFileSrc(prepared.path);
        audio.load();
      },
      (error: unknown) => {
        if (current !== request) return;
        current = null;
        set({ track: null, phase: "idle", pack: null, windows: null });
        setSearchPlaying(null);
        report(error);
      },
    );
  };

  audio.addEventListener("loadedmetadata", () => {
    if (get().phase !== "ready") return;
    const duration = Number.isFinite(audio.duration) ? audio.duration : null;
    set({ durationSec: duration ?? get().durationSec });
    const start = pendingStart;
    pendingStart = null;
    if (start !== null && start > 0 && (duration === null || start < duration)) audio.currentTime = start;
    set({ currentSec: audio.currentTime });
    startPlayback();
  });
  audio.addEventListener("durationchange", () => {
    if (get().phase === "ready" && Number.isFinite(audio.duration)) set({ durationSec: audio.duration });
  });
  const clock = () => {
    if (get().phase === "ready") set({ currentSec: audio.currentTime });
  };
  audio.addEventListener("timeupdate", clock);
  audio.addEventListener("seeked", clock);
  audio.addEventListener("play", () => {
    const track = get().track;
    if (get().phase !== "ready" || !track) return;
    set({ paused: false });
    setSearchPlaying(track);
  });
  const stopped = () => {
    if (get().phase !== "ready") return; // our own pause while switching tracks
    set({ paused: true });
    setSearchPlaying(null);
  };
  audio.addEventListener("pause", stopped);
  audio.addEventListener("ended", stopped);
  audio.addEventListener("error", () => {
    if (get().phase !== "ready") return;
    current = null;
    set({ phase: "idle", paused: true });
    setSearchPlaying(null);
    useToastStore.getState().show("This file cannot be played. It may be damaged or in a format the player does not support.", "error");
  });

  const volume = loadVolume();
  audio.volume = volume;

  return {
    track: null,
    phase: "idle",
    pack: null,
    paused: true,
    currentSec: 0,
    durationSec: null,
    volume,
    muted: false,
    windows: null,
    bestStartSec: null,
    glide: 0,
    extracting: false,

    play: (track, startSec) => {
      const state = get();
      if (state.track?.audioId === track.audioId && state.phase === "ready") {
        // The same track again (a row's play button after a pause): resume where it is.
        startPlayback();
        return;
      }
      begin(track, startSec);
    },

    toggle: () => {
      const { phase } = get();
      if (phase !== "ready") return;
      if (audio.paused) startPlayback();
      else audio.pause();
    },

    pause: () => {
      if (get().phase === "ready") audio.pause();
    },

    seek: (sec) => {
      if (get().phase !== "ready") return;
      const max = Number.isFinite(audio.duration) ? audio.duration : Infinity;
      audio.currentTime = Math.min(max, Math.max(0, sec));
      set({ currentSec: audio.currentTime });
    },

    seekBy: (delta) => get().seek(audio.currentTime + delta),

    jumpToBest: () => {
      const { track, bestStartSec: best, phase } = get();
      if (!track || phase !== "ready" || best === null) return;
      set((s) => ({ glide: s.glide + 1 }));
      get().seek(best);
      if (audio.paused) startPlayback();
    },

    fromStart: () => {
      if (get().phase !== "ready") return;
      get().seek(0);
      if (audio.paused) startPlayback();
    },

    step: (delta) => {
      const track = get().track;
      const search = useSearchStore.getState();
      const source: RowSource = track?.source ?? "results";
      const rows = source === "shortlist" ? search.shortlist.map(shortlistRow) : (search.response?.rows ?? []);
      if (rows.length === 0) return;
      let index = track ? rows.findIndex((r) => r.group_id === track.groupId) : -1;
      if (index < 0) index = delta > 0 ? -1 : rows.length;
      for (let i = index + delta; i >= 0 && i < rows.length; i += delta) {
        const row = rows[i];
        if (!row?.online) continue; // an offline row would only toast; the next playable one is what "next" means
        if (source === "shortlist") search.setShortlistActive(i);
        else search.setActive(i);
        search.play(row, row.audio_id, row.best_start_sec, source);
        return;
      }
      const what = source === "shortlist" ? "entry" : "result";
      useToastStore.getState().show(delta > 0 ? `That was the last ${what}.` : `That was the first ${what}.`);
    },

    setVolume: (next) => {
      const volume = Math.min(1, Math.max(0, next));
      audio.volume = volume;
      audio.muted = false;
      saveVolume(volume);
      set({ volume, muted: false });
    },

    toggleMute: () => {
      audio.muted = !audio.muted;
      set({ muted: audio.muted });
    },

    toggleStar: () => {
      const track = get().track;
      if (!track) return;
      const row = useSearchStore.getState().rowForGroup(track.groupId);
      if (row) {
        set({ track: { ...track, starred: !row.starred } });
        useSearchStore.getState().toggleStar(row);
        return;
      }
      // Played from somewhere else than the results and the shortlist: star the group directly.
      const next = !track.starred;
      set({ track: { ...track, starred: next } });
      (next ? commands.star(track.groupId) : commands.unstar(track.groupId)).then(
        () => void useSearchStore.getState().refreshShortlist(),
        (error: unknown) => {
          set((s) => (s.track?.groupId === track.groupId ? { track: { ...s.track, starred: !next } } : {}));
          report(error);
        },
      );
    },

    reveal: (audioId) => {
      const id = audioId ?? get().track?.audioId;
      if (id === undefined) return;
      const request = newRequest("reveal");
      background.set(request, { notified: false });
      commands
        .revealAudio(request, id)
        .catch(report)
        .finally(() => background.delete(request));
    },

    extract: async () => {
      const track = get().track;
      if (!track || get().extracting) return;
      let dir: string | null;
      try {
        dir = await commands.pickFolder("Extract to…");
      } catch (error) {
        report(error);
        return;
      }
      if (!dir) return;
      const request = newRequest("extract");
      background.set(request, { notified: false });
      set({ extracting: true });
      try {
        const path = await commands.extractAudioTo(request, track.audioId, dir);
        useToastStore.getState().show(`Saved a copy to ${path}`);
      } catch (error) {
        report(error);
      } finally {
        background.delete(request);
        set({ extracting: false });
      }
    },

    clear: () => {
      current = null;
      audio.removeAttribute("src");
      audio.load();
      set({ track: null, phase: "idle", pack: null, paused: true, currentSec: 0, durationSec: null, windows: null, bestStartSec: null });
      setSearchPlaying(null);
    },

    cancelPrepare: () => {
      if (get().phase !== "preparing") return;
      // The request the backend is still working on: it stops copying and cleans up; its late result is ignored.
      if (current !== null) void commands.cancelPrepare(current).catch(() => undefined);
      current = null;
      set({ track: null, phase: "idle", pack: null, windows: null });
      setSearchPlaying(null);
    },
  };
});

/** Routes row intents and "Preparing pack…" progress to the player. Returns the cleanup. Call once, from the app root. */
export function connectPlayer(): () => void {
  const player = () => usePlayerStore.getState();
  const unsubscribe = useSearchStore.subscribe((state, previous) => {
    const intent = state.intent;
    if (intent === null || intent === previous.intent) return;
    handleIntent(intent);
  });
  const listened = events.preparePackProgress.listen((e) => onProgress(e.payload));
  const library = events.libraryChanged.listen((e) => {
    if (e.payload.reason === "root_removed" || e.payload.reason === "scan") void dropIfGone(player());
  });
  const onKey = (e: KeyboardEvent) => handleKey(e, player());
  document.addEventListener("keydown", onKey);
  return () => {
    unsubscribe();
    document.removeEventListener("keydown", onKey);
    void listened.then((unlisten) => unlisten());
    void library.then((unlisten) => unlisten());
  };
}

/** The track's folder was removed (or its file pruned by a scan): stop showing it. The backend says whether it is still known. */
async function dropIfGone(player: PlayerState) {
  const track = player.track;
  if (!track || player.phase === "idle") return;
  try {
    await commands.checkLocationOnline(track.audioId);
  } catch (error) {
    if (typeof error !== "object" || error === null || !("kind" in error) || error.kind !== "not_found") return;
    if (usePlayerStore.getState().track?.audioId !== track.audioId) return;
    player.pause();
    usePlayerStore.getState().clear();
    useToastStore.getState().show(`${track.title} is no longer in your library.`);
  }
}

function handleIntent(intent: PlayerIntent) {
  const player = usePlayerStore.getState();
  if (intent.action === "pause") {
    if (player.phase === "preparing") player.cancelPrepare();
    else if (player.track?.audioId === intent.audioId) player.pause();
  } else if (intent.action === "reveal") {
    player.reveal(intent.audioId);
  } else {
    const row = useSearchStore.getState().rowForGroup(intent.groupId, intent.source);
    if (row) player.play(trackFromRow(row, intent.audioId, intent.searchId, intent.source), intent.startSec);
  }
}

function onProgress(p: PreparePackProgress) {
  if (p.stage !== "preparing_pack") return;
  const state = usePlayerStore.getState();
  if (state.phase === "preparing" && state.track?.audioId === p.audio_id) {
    usePlayerStore.setState({ pack: { done: p.done, total: p.total } });
    return;
  }
  const op = background.get(p.request_id);
  if (op && !op.notified) {
    op.notified = true;
    useToastStore.getState().show("Preparing pack… the first time from a pack takes a few seconds.");
  }
}

/** True for the elements that keep their own keys (typing, buttons, sliders, menus). */
function keepsKeys(target: EventTarget | null, key: string): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName)) return true;
  if (target.closest("[role=menu], [role=listbox], dialog")) return true;
  // Space / Enter belong to a focused button or link; arrows to a focused slider.
  if (key === " ") return target.closest("button, a, [role=button], [role=slider]") !== null;
  return target.closest("[role=slider]") !== null;
}

/** Space play/pause, Left/Right seek, N/P next/previous (PLAN section 5); keys another control already handled are left. */
export function handleKey(e: KeyboardEvent, player: PlayerState) {
  if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey) return;
  if (keepsKeys(e.target, e.key)) return;
  switch (e.key) {
    case " ":
      player.toggle();
      break;
    case "ArrowLeft":
      player.seekBy(-SEEK_STEP_SEC);
      break;
    case "ArrowRight":
      player.seekBy(SEEK_STEP_SEC);
      break;
    case "n":
    case "N":
      player.step(1);
      break;
    case "p":
    case "P":
      player.step(-1);
      break;
    default:
      return;
  }
  e.preventDefault();
}
