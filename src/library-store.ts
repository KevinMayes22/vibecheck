import { create } from "zustand";
import { commands, events } from "./bindings";
import type { MissingRootDto, RebindProposalDto, RootDto, ScanErrorDto, ScanFinishedDto, ScanProgressDto, ScanQueueDto } from "./bindings";
import { useSearchStore } from "./search-store";
import { describe } from "./store";

/** A question the user must answer. The backend decides when to ask; this only mirrors it. */
export type Prompt =
  /** A drive that looks like a stored one. `addPath` is set when the question came from adding a folder. */
  | { kind: "rebind"; rebind: RebindProposalDto; addPath: string | null; rootId: number | null }
  /** The folder is gone from a connected drive: remove the root or keep it. */
  | { kind: "missing"; rootId: number; path: string }
  /** Confirm removing a root. */
  | { kind: "remove"; rootId: number };

/** A line under the root list ("Already covered by ...", "Could not scan ..."). */
export interface Notice {
  id: number;
  tone: "info" | "error";
  text: string;
  /** The root it is about: a later successful scan of that root clears it. */
  rootId?: number;
}

interface LibraryState {
  roots: RootDto[];
  queue: ScanQueueDto | null;
  /** How the latest scan of each root ended (this session). */
  results: Record<number, ScanFinishedDto>;
  /** Recorded scan errors per root (the backend counts them with the roots). */
  errorCounts: Record<number, number>;
  /** How fast the running scan indexes, in tracks a minute; null until it has run long enough to say. */
  speed: number | null;
  notices: Notice[];
  /** A question raised by this window's own action (add a folder, remove a root). */
  prompt: Prompt | null;
  /** Automatic prompts the user closed without answering (`rebind:3`, `missing:5`). */
  dismissed: string[];
  adding: boolean;
  errorsOpen: boolean;
  errorsRoot: number | null;
  errors: ScanErrorDto[];

  /** Reads the roots and the queue once and keeps mirroring the backend's events. Returns the unsubscribe function. */
  connect: () => Promise<() => void>;
  refresh: () => Promise<void>;
  /** Native folder picker, then add the folder (the backend queues its scan). True when a root now exists for it. */
  addFolder: () => Promise<boolean>;
  rescan: (rootId: number) => Promise<void>;
  rescanAll: () => Promise<void>;
  cancel: (rootId: number) => Promise<void>;
  cancelAll: () => Promise<void>;
  askRemove: (rootId: number) => void;
  removeRoot: (rootId: number) => Promise<void>;
  confirmMissing: (rootId: number) => Promise<void>;
  keepMissing: (rootId: number) => Promise<void>;
  askRebind: (root: RootDto) => void;
  confirmRebind: () => Promise<void>;
  /** "No, a different disk": add the folder as a new volume; for a stored root this just closes the question. */
  newVolume: () => Promise<void>;
  closePrompt: () => void;
  dismissNotice: (id: number) => void;
  openErrors: (rootId?: number) => Promise<void>;
  selectErrorsRoot: (rootId: number) => Promise<void>;
  closeErrors: () => void;
}

/** The question to show now: the one this window raised, else one the backend state calls for. */
export function currentPrompt(s: Pick<LibraryState, "prompt" | "roots" | "queue" | "dismissed">): Prompt | null {
  if (s.prompt) return s.prompt;
  const rebindRoot = s.roots.find((r) => r.state === "unconfirmed" && r.rebind && !s.dismissed.includes(`rebind:${r.id}`));
  if (rebindRoot?.rebind) return { kind: "rebind", rebind: rebindRoot.rebind, addPath: null, rootId: rebindRoot.id };
  const missing: MissingRootDto | undefined = s.queue?.awaiting_confirmation.find((m) => !s.dismissed.includes(`missing:${m.root_id}`));
  if (missing) return { kind: "missing", rootId: missing.root_id, path: missing.path };
  return null;
}

/** Wording for errors a button press can hit. */
export function actionError(error: unknown): string {
  if (typeof error === "object" && error !== null && "kind" in error && error.kind === "no_model") {
    return "Scanning needs the search model. Download it from Setup first.";
  }
  return describe(error);
}

let nextNotice = 1;

/** Where the running scan's speed is measured from. */
let pace: { rootId: number; at: number; embedded: number } | null = null;
/** Speed is only said once a scan has run this long and indexed something: before that it would be noise. */
const SPEED_AFTER_MS = 15_000;

/** Tracks a minute indexed since the scan's first report; null while there is too little to measure. */
function nextSpeed(p: ScanProgressDto): number | null {
  const now = Date.now();
  if (!pace || pace.rootId !== p.root_id || p.embedded < pace.embedded) pace = { rootId: p.root_id, at: now, embedded: p.embedded };
  const elapsed = now - pace.at;
  const done = p.embedded - pace.embedded;
  return elapsed >= SPEED_AFTER_MS && done > 0 ? Math.round((done / elapsed) * 60_000) : null;
}

export const useLibraryStore = create<LibraryState>((set, get) => {
  const notify = (text: string, tone: Notice["tone"] = "info", rootId?: number) =>
    set((s) => ({ notices: [...s.notices.filter((n) => n.text !== text), { id: nextNotice++, tone, text, rootId }].slice(-3) }));

  const loadErrors = async (rootId: number | null) => {
    if (rootId === null) return set({ errors: [] });
    try {
      set({ errors: await commands.scanErrorsList(rootId) });
    } catch (error) {
      notify(describe(error), "error");
    }
  };

  const refresh = async () => {
    try {
      const [roots, queue] = await Promise.all([commands.rootsList(), commands.scanQueue()]);
      const errorCounts = Object.fromEntries(roots.map((r) => [r.id, r.error_count]));
      set((s) => ({
        roots,
        queue,
        errorCounts,
        // A prompt about a root that is gone has nothing left to ask.
        prompt: s.prompt && "rootId" in s.prompt && s.prompt.rootId !== null && !roots.some((r) => r.id === s.prompt?.rootId) ? null : s.prompt,
      }));
      if (get().errorsOpen) {
        const open = get().errorsRoot;
        await loadErrors(open !== null && roots.some((r) => r.id === open) ? open : (roots.find((r) => (errorCounts[r.id] ?? 0) > 0)?.id ?? null));
      }
    } catch (error) {
      notify(describe(error), "error");
    }
  };

  const run = async (op: () => Promise<unknown>) => {
    try {
      await op();
    } catch (error) {
      notify(actionError(error), "error");
    }
  };

  return {
    roots: [],
    queue: null,
    results: {},
    errorCounts: {},
    speed: null,
    notices: [],
    prompt: null,
    dismissed: [],
    adding: false,
    errorsOpen: false,
    errorsRoot: null,
    errors: [],

    connect: async () => {
      const searchRefresh = () => useSearchStore.getState().libraryChanged();
      const unlisten = await Promise.all([
        events.scanQueue.listen((e) => set({ queue: e.payload.queue })),
        events.scanProgress.listen((e) => {
          const p = e.payload.progress;
          set((s) => ({
            speed: nextSpeed(p),
            queue: s.queue ? { ...s.queue, progress: p } : { running: p.root_id, pending: [], awaiting_confirmation: [], progress: p },
          }));
        }),
        events.scanFinished.listen((e) => {
          const result = e.payload.result;
          pace = null;
          set((s) => ({
            speed: null,
            results: { ...s.results, [result.root_id]: result },
            // A scan that now works makes the old "could not scan" message about the same folder stale.
            notices: result.outcome.kind === "completed" ? s.notices.filter((n) => n.rootId !== result.root_id) : s.notices,
          }));
          if (result.outcome.kind === "failed") notify(`Scan failed: ${result.outcome.error}`, "error", result.root_id);
        }),
        events.libraryChanged.listen(() => void refresh()),
        events.rootOnline.listen(() => {
          void refresh();
          searchRefresh();
        }),
        events.rootOffline.listen(() => {
          void refresh();
          searchRefresh();
        }),
        events.rootMissing.listen(() => void refresh()),
        events.rootUnconfirmed.listen(() => void refresh()),
      ]);
      await refresh();
      return () => unlisten.forEach((u) => u());
    },

    refresh,

    addFolder: async () => {
      if (get().adding) return false;
      set({ adding: true });
      try {
        const path = await commands.pickFolder("Add music folder");
        if (!path) return false;
        const added = await commands.rootAdd(path, null);
        switch (added.kind) {
          case "added":
            if (added.absorbed.length > 0) notify(`Merged ${added.absorbed.length} existing folder${added.absorbed.length === 1 ? "" : "s"} into this one. Their tracks were kept.`);
            if (!added.scan_queued && added.scan_error) notify(`Added, but not scanned yet: ${added.scan_error}`, "error");
            await refresh();
            return true;
          case "already_added":
            notify("That folder is already in your library.");
            return true;
          case "rebind_proposed":
            set({ prompt: { kind: "rebind", rebind: added.rebind, addPath: added.path, rootId: null } });
            return false;
        }
      } catch (error) {
        notify(describe(error), "error");
        return false;
      } finally {
        set({ adding: false });
      }
    },

    rescan: (rootId) => run(() => commands.scanRoot(rootId)),
    rescanAll: () => run(() => commands.scanAll()),
    cancel: (rootId) => run(() => commands.scanCancel(rootId)),
    cancelAll: () => run(() => commands.scanCancelAll()),

    askRemove: (rootId) => set({ prompt: { kind: "remove", rootId } }),
    removeRoot: async (rootId) => {
      set({ prompt: null });
      await run(() => commands.rootRemove(rootId));
      await refresh();
    },
    confirmMissing: async (rootId) => {
      set({ prompt: null });
      await run(() => commands.rootConfirmMissing(rootId));
      await refresh();
    },
    keepMissing: async (rootId) => {
      set((s) => ({ prompt: null, dismissed: [...s.dismissed, `missing:${rootId}`] }));
      await run(() => commands.rootKeepMissing(rootId));
      await refresh();
    },

    askRebind: (root) => {
      if (!root.rebind) return;
      set((s) => ({ dismissed: s.dismissed.filter((k) => k !== `rebind:${root.id}`), prompt: { kind: "rebind", rebind: root.rebind as RebindProposalDto, addPath: null, rootId: root.id } }));
    },
    confirmRebind: async () => {
      const p = currentPrompt(get());
      if (p?.kind !== "rebind") return;
      set({ prompt: null });
      await run(async () => {
        const added = await commands.rebindConfirm(p.rebind.volume_id, p.rebind.key, p.addPath);
        if (added?.kind === "added" && !added.scan_queued && added.scan_error) notify(`Added, but not scanned yet: ${added.scan_error}`, "error");
      });
      await refresh();
    },
    newVolume: async () => {
      const p = currentPrompt(get());
      if (p?.kind !== "rebind") return;
      set((s) => ({ prompt: null, dismissed: p.rootId === null ? s.dismissed : [...s.dismissed, `rebind:${p.rootId}`] }));
      if (p.addPath !== null) {
        const path = p.addPath;
        await run(async () => {
          const added = await commands.rootAdd(path, "new_volume");
          if (added.kind === "added" && !added.scan_queued && added.scan_error) notify(`Added, but not scanned yet: ${added.scan_error}`, "error");
        });
        await refresh();
      }
    },
    closePrompt: () =>
      set((s) => {
        const p = currentPrompt(s);
        if (!p) return {};
        const key = p.kind === "rebind" && p.rootId !== null ? `rebind:${p.rootId}` : p.kind === "missing" ? `missing:${p.rootId}` : null;
        return { prompt: null, dismissed: key && !s.dismissed.includes(key) ? [...s.dismissed, key] : s.dismissed };
      }),

    dismissNotice: (id) => set((s) => ({ notices: s.notices.filter((n) => n.id !== id) })),

    openErrors: async (rootId) => {
      const s = get();
      const target = rootId ?? s.errorsRoot ?? s.roots.find((r) => (s.errorCounts[r.id] ?? 0) > 0)?.id ?? s.roots[0]?.id ?? null;
      set({ errorsOpen: true, errorsRoot: target });
      await loadErrors(target);
    },
    selectErrorsRoot: async (rootId) => {
      set({ errorsRoot: rootId });
      await loadErrors(rootId);
    },
    closeErrors: () => set({ errorsOpen: false }),
  };
});
