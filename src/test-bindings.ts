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
    modelDownload: vi.fn(),
    modelCancel: vi.fn(() => Promise.resolve(null)),
    modelImport: vi.fn(),
    pickFiles: vi.fn(),
    tokenSet: vi.fn(() => Promise.resolve(null)),
    tokenClear: vi.fn(() => Promise.resolve(null)),
    openModelPage: vi.fn(() => Promise.resolve(null)),
    openModelsFolder: vi.fn(() => Promise.resolve(null)),
    search: vi.fn(),
    moreLikeThis: vi.fn(),
    star: vi.fn(() => Promise.resolve(null)),
    unstar: vi.fn(() => Promise.resolve(null)),
    packsList: vi.fn((): Promise<unknown> => Promise.resolve([])),
    rootsList: vi.fn((): Promise<unknown> => Promise.resolve([])),
    packKindOverride: vi.fn(() => Promise.resolve(null)),
    pickFolder: vi.fn((): Promise<unknown> => Promise.resolve(null)),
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
    checkLocationOnline: vi.fn((_id: number): Promise<unknown> => Promise.resolve({ online: false, volume_label: null })),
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
  };
  return { commands, events, listeners };
}

/** The one mock instance shared by `vi.mock("./bindings")` and the tests. */
export const bindings = mockBindings();

/** Emits a backend event to whoever subscribed. */
export function emit(name: string, payload: unknown) {
  bindings.listeners.get(name)?.forEach((cb) => cb({ payload }));
}
