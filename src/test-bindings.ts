import { vi } from "vitest";

/** Mocked `./bindings`: every command is a spy; tests set return values. Used through `vi.mock("./bindings", ...)`. */
export function mockBindings() {
  const listeners = new Map<string, Set<(e: { payload: unknown }) => void>>();
  const event = (name: string) => ({
    listen: (cb: (e: { payload: unknown }) => void) => {
      const set = listeners.get(name) ?? new Set();
      set.add(cb);
      listeners.set(name, set);
      return Promise.resolve(() => void set.delete(cb));
    },
  });
  const commands = {
    modelsOverview: vi.fn(),
    engineState: vi.fn(),
    deviceGet: vi.fn(),
    deviceSet: vi.fn(),
    settingsGet: vi.fn((): Promise<unknown> => Promise.resolve(null)),
    settingsSet: vi.fn((s: unknown): Promise<unknown> => Promise.resolve(s)),
    modelDownload: vi.fn(),
    modelCancel: vi.fn(() => Promise.resolve(null)),
    modelImport: vi.fn(),
    pickFiles: vi.fn(),
    tokenSet: vi.fn(() => Promise.resolve(null)),
    tokenClear: vi.fn(() => Promise.resolve(null)),
    openModelPage: vi.fn(() => Promise.resolve(null)),
    openModelsFolder: vi.fn(() => Promise.resolve(null)),
    openNotices: vi.fn(() => Promise.resolve(null)),
    openLogsFolder: vi.fn(() => Promise.resolve(null)),
    search: vi.fn(),
    moreLikeThis: vi.fn(),
    star: vi.fn((_group: number): Promise<unknown> => Promise.resolve(null)),
    unstar: vi.fn((_group: number): Promise<unknown> => Promise.resolve(null)),
    shortlistList: vi.fn((): Promise<unknown> => Promise.resolve([])),
    packsList: vi.fn((): Promise<unknown> => Promise.resolve([])),
    rootsList: vi.fn((): Promise<unknown> => Promise.resolve([])),
    packKindOverride: vi.fn(() => Promise.resolve(null)),
    rootAdd: vi.fn(),
    rebindConfirm: vi.fn(() => Promise.resolve(null)),
    rootRemove: vi.fn(() => Promise.resolve(null)),
    rootConfirmMissing: vi.fn(() => Promise.resolve(null)),
    rootKeepMissing: vi.fn(() => Promise.resolve(null)),
    scanRoot: vi.fn((_id: number) => Promise.resolve("queued")),
    scanAll: vi.fn(() => Promise.resolve(0)),
    scanCancel: vi.fn((_id: number) => Promise.resolve(true)),
    scanCancelAll: vi.fn(() => Promise.resolve(null)),
    scanQueue: vi.fn((): Promise<unknown> => Promise.resolve({ running: null, pending: [], awaiting_confirmation: [], progress: null })),
    scanErrorsList: vi.fn((_id: number): Promise<unknown[]> => Promise.resolve([])),
    windowScores: vi.fn((_search: number, _audio: number, _main: number | null): Promise<unknown> => Promise.resolve(null)),
    cancelPrepare: vi.fn((_request: string): Promise<unknown> => Promise.resolve(null)),
    prepareAudio: vi.fn((_request: string, audio: number): Promise<unknown> => Promise.resolve({ audio_id: audio, path: `C:\Lib\${audio}.wav`, source: "loose" })),
    revealAudio: vi.fn((_request: string, _audio: number): Promise<unknown> => Promise.resolve(null)),
    extractAudioTo: vi.fn((_request: string, _audio: number, dir: string): Promise<unknown> => Promise.resolve(`${dir}\a.wav`)),
    dragOutPrepare: vi.fn((_request: string, _audio: number): Promise<unknown> => Promise.resolve(null)),
    startDragOut: vi.fn((_audio: number): Promise<unknown> => Promise.resolve(null)),
    pickFolder: vi.fn((_title: string | null): Promise<unknown> => Promise.resolve(null)),
    checkLocationOnline: vi.fn((_id: number): Promise<unknown> => Promise.resolve({ online: false, volume_label: null })),
    modelUpdateState: vi.fn((): Promise<unknown> => Promise.resolve(null)),
    modelUpdateStart: vi.fn((): Promise<unknown> => Promise.resolve(null)),
    modelUpdateLater: vi.fn((): Promise<unknown> => Promise.resolve(null)),
    modelUpdateSwitchNow: vi.fn((): Promise<unknown> => Promise.resolve(null)),
  };
  const events = {
    modelStatusChanged: event("model-status-changed"),
    libraryChanged: event("library-changed"),
    modelDownloadProgress: event("model-download-progress"),
    engineStateChanged: event("engine-state-changed"),
    scanQueue: event("scan-queue"),
    scanProgress: event("scan-progress"),
    scanFinished: event("scan-finished"),
    rootOnline: event("root-online"),
    rootOffline: event("root-offline"),
    rootMissing: event("root-missing"),
    rootUnconfirmed: event("root-unconfirmed"),
    preparePackProgress: event("prepare-pack-progress"),
    modelUpdateChanged: event("model-update-changed"),
  };
  return { commands, events, listeners };
}

/** The one mock instance shared by `vi.mock("./bindings")` and the tests. */
export const bindings = mockBindings();

/** Emits a backend event to whoever subscribed. */
export function emit(name: string, payload: unknown) {
  bindings.listeners.get(name)?.forEach((cb) => cb({ payload }));
}
