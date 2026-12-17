import { create } from "zustand";
import { commands, events } from "./bindings";
import type {
  AppError,
  DeviceInfoDto,
  DeviceSetting,
  EngineStateDto,
  ImportOutcomeDto,
  ModelProgressDto,
  ModelStatusDto,
  ModelUpdateDto,
  ModelsOverviewDto,
  Settings,
} from "./bindings";
import { nextRate } from "./format";
import type { RateSample } from "./format";

export type View = "setup" | "workspace" | "settings" | "shortlist";

/** The backend refused a download with 401/403: show the terms / token prompt. */
export interface AccessPrompt {
  modelId: string;
  pageUrl: string;
  /** A token was sent and rejected (as opposed to none being set). */
  tokenSent: boolean;
}

/** What the backend is doing to a model right now (this window started it). */
export interface Running {
  modelId: string;
  kind: "download" | "import";
}

/** Latest progress report plus the smoothed rate. */
export interface TransferProgress extends ModelProgressDto {
  bytesPerSec: number | null;
}

/** Mirror of backend state. Render-only: no business logic lives here. */
interface AppState {
  overview: ModelsOverviewDto | null;
  engine: EngineStateDto | null;
  device: DeviceInfoDto | null;
  settings: Settings | null;
  view: View | null;
  running: Running | null;
  progress: TransferProgress | null;
  access: AccessPrompt | null;
  importOutcome: ImportOutcomeDto | null;
  /** The model update prompt and its progress (VC-21), as the backend reports it. */
  update: ModelUpdateDto | null;
  /** The "running on the CPU" notice was closed (this session). */
  deviceNoticeDismissed: boolean;
  error: string | null;
  /** Reads the backend state once and keeps mirroring its events. Returns the unsubscribe function. */
  connect: () => Promise<() => void>;
  goto: (view: View) => void;
  download: (modelId: string) => Promise<void>;
  cancel: (modelId: string) => Promise<void>;
  importFiles: (modelId: string) => Promise<void>;
  /** Stores the token, then retries the download. The token is never kept in this store. */
  saveTokenAndRetry: (modelId: string, token: string) => Promise<void>;
  saveToken: (token: string) => Promise<void>;
  clearToken: () => Promise<void>;
  dismissAccess: () => void;
  dismissDeviceNotice: () => void;
  setDevice: (device: DeviceSetting) => Promise<void>;
  /** Saves new settings; the backend sanitizes them and the stored result is mirrored back. */
  saveSettings: (settings: Settings) => Promise<void>;
  openModelPage: (modelId: string) => Promise<void>;
  openModelsFolder: () => Promise<void>;
  openNotices: () => Promise<void>;
  openLogsFolder: () => Promise<void>;
  /** "Update" / "Resume": the backend downloads the new model, then re-indexes in the background. */
  startUpdate: () => Promise<void>;
  /** "Later": the backend hides the prompt for this session. */
  updateLater: () => Promise<void>;
  /** "Switch now, re-index offline drives later". */
  switchNow: () => Promise<void>;
}

function isAppError(error: unknown): error is AppError {
  return typeof error === "object" && error !== null && "kind" in error;
}

export function describe(error: unknown): string {
  if (isAppError(error)) return "message" in error ? error.message : error.kind.replace(/_/g, " ");
  return String(error);
}

/** The model the app searches with. */
export function defaultModel(overview: ModelsOverviewDto | null): ModelStatusDto | undefined {
  return overview?.models.find((m) => m.id === overview.default_model_id);
}

export const useAppStore = create<AppState>((set, get) => {
  let rate: RateSample | null = null;

  const refreshOverview = async () => {
    try {
      set({ overview: await commands.modelsOverview() });
    } catch (error) {
      set({ error: describe(error) });
    }
  };
  const refreshDevice = async () => {
    try {
      set({ device: await commands.deviceGet() });
    } catch (error) {
      set({ error: describe(error) });
    }
  };
  const refreshUpdate = async () => {
    try {
      set({ update: (await commands.modelUpdateState()) ?? null });
    } catch (error) {
      set({ error: describe(error) });
    }
  };
  /** Routes the error of an update action: terms/token prompt, silent for cancel/busy, else shown. */
  const updateAction = async (op: () => Promise<ModelUpdateDto>) => {
    set({ error: null, access: null });
    try {
      set({ update: await op() });
    } catch (error) {
      if (isAppError(error) && error.kind === "needs_terms_or_token") {
        set({ access: { modelId: error.model_id, pageUrl: error.model_page_url, tokenSent: error.token_sent } });
      } else if (!isAppError(error) || (error.kind !== "cancelled" && error.kind !== "busy")) {
        set({ error: describe(error) });
      }
      await refreshUpdate();
    } finally {
      await refreshOverview();
    }
  };
  /** Runs one model operation; the backend decides the outcome, this only routes the error kinds. */
  const run = async (modelId: string, kind: Running["kind"], op: () => Promise<unknown>) => {
    if (get().running) return;
    rate = null;
    set({ running: { modelId, kind }, progress: null, access: null, importOutcome: null, error: null });
    try {
      await op();
    } catch (error) {
      if (isAppError(error) && error.kind === "needs_terms_or_token") {
        set({ access: { modelId: error.model_id, pageUrl: error.model_page_url, tokenSent: error.token_sent } });
      } else if (!isAppError(error) || (error.kind !== "cancelled" && error.kind !== "busy")) {
        set({ error: describe(error) });
      }
    } finally {
      set({ running: null, progress: null });
      await refreshOverview();
    }
  };

  return {
    overview: null,
    engine: null,
    device: null,
    settings: null,
    view: null,
    running: null,
    progress: null,
    access: null,
    importOutcome: null,
    update: null,
    deviceNoticeDismissed: false,
    error: null,

    connect: async () => {
      const unlisten = await Promise.all([
        events.modelStatusChanged.listen(() => void refreshOverview()),
        events.modelDownloadProgress.listen((e) => {
          const p = e.payload.progress;
          const previous = get().progress;
          rate = nextRate(rate, p.overall_done, Date.now());
          set({ progress: { ...p, bytesPerSec: rate.bytesPerSec } });
          // A new file started: the files before it are finished, so re-read their states.
          if (previous && previous.path !== p.path) void refreshOverview();
        }),
        events.engineStateChanged.listen((e) => {
          set({ engine: e.payload.state });
          void refreshDevice();
        }),
        events.modelUpdateChanged.listen((e) => set({ update: e.payload.update })),
      ]);
      void refreshUpdate();
      try {
        const [overview, engine, device, settings] = await Promise.all([
          commands.modelsOverview(),
          commands.engineState(),
          commands.deviceGet(),
          commands.settingsGet(),
        ]);
        const ready = defaultModel(overview)?.state === "ready";
        set((s) => ({ overview, engine, device, settings, error: null, view: s.view ?? (ready ? "workspace" : "setup") }));
      } catch (error) {
        set({ error: describe(error), view: get().view ?? "setup" });
      }
      return () => unlisten.forEach((u) => u());
    },

    goto: (view) => set({ view }),

    download: async (modelId) => {
      await run(modelId, "download", () => commands.modelDownload(modelId));
    },

    cancel: async (modelId) => {
      try {
        await commands.modelCancel(modelId);
      } catch (error) {
        set({ error: describe(error) });
      }
    },

    importFiles: async (modelId) => {
      if (get().running) return;
      let paths: string[] | null;
      try {
        paths = await commands.pickFiles("Import model files");
      } catch (error) {
        set({ error: describe(error) });
        return;
      }
      if (!paths || paths.length === 0) return;
      await run(modelId, "import", async () => {
        const outcome = await commands.modelImport(modelId, paths);
        set({ importOutcome: outcome });
      });
    },

    saveTokenAndRetry: async (modelId, token) => {
      try {
        await commands.tokenSet(token);
      } catch (error) {
        set({ error: describe(error) });
        return;
      }
      await refreshOverview();
      await get().download(modelId);
    },

    saveToken: async (token) => {
      try {
        await commands.tokenSet(token);
        set({ error: null });
      } catch (error) {
        set({ error: describe(error) });
      }
      await refreshOverview();
    },

    clearToken: async () => {
      try {
        await commands.tokenClear();
        set({ error: null });
      } catch (error) {
        set({ error: describe(error) });
      }
      await refreshOverview();
    },

    dismissAccess: () => set({ access: null }),
    dismissDeviceNotice: () => set({ deviceNoticeDismissed: true }),

    setDevice: async (device) => {
      try {
        set({ device: await commands.deviceSet(device), error: null });
      } catch (error) {
        set({ error: describe(error) });
      }
    },

    saveSettings: async (settings) => {
      try {
        set({ settings: await commands.settingsSet(settings), error: null });
      } catch (error) {
        set({ error: describe(error) });
      }
    },

    openModelPage: async (modelId) => {
      try {
        await commands.openModelPage(modelId);
      } catch (error) {
        set({ error: describe(error) });
      }
    },

    openNotices: async () => {
      try {
        await commands.openNotices();
      } catch (error) {
        set({ error: describe(error) });
      }
    },

    openLogsFolder: async () => {
      try {
        await commands.openLogsFolder();
      } catch (error) {
        set({ error: describe(error) });
      }
    },

    openModelsFolder: async () => {
      try {
        await commands.openModelsFolder();
      } catch (error) {
        set({ error: describe(error) });
      }
    },

    startUpdate: () => updateAction(() => commands.modelUpdateStart()),
    updateLater: () => updateAction(() => commands.modelUpdateLater()),
    switchNow: () => updateAction(() => commands.modelUpdateSwitchNow()),
  };
});
