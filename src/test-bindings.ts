import { vi } from "vitest";

/** Mocked `./bindings`: every command is a spy; tests set return values. Used through `vi.mock("./bindings", ...)`. */
export function mockBindings() {
  const listeners = new Map<string, (e: { payload: unknown }) => void>();
  const event = (name: string) => ({
    listen: (cb: (e: { payload: unknown }) => void) => {
      listeners.set(name, cb);
      return Promise.resolve(() => listeners.delete(name));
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
    search: vi.fn(),
    moreLikeThis: vi.fn(),
    star: vi.fn(() => Promise.resolve(null)),
    unstar: vi.fn(() => Promise.resolve(null)),
    packsList: vi.fn((): Promise<unknown> => Promise.resolve([])),
    rootsList: vi.fn((): Promise<unknown> => Promise.resolve([])),
    packKindOverride: vi.fn(() => Promise.resolve(null)),
    windowScores: vi.fn((_search: number, _audio: number): Promise<unknown> => Promise.resolve(null)),
    prepareAudio: vi.fn((_request: string, audio: number): Promise<unknown> => Promise.resolve({ audio_id: audio, path: `C:\Lib\${audio}.wav`, source: "loose" })),
    revealAudio: vi.fn((_request: string, _audio: number): Promise<unknown> => Promise.resolve(null)),
    extractAudioTo: vi.fn((_request: string, _audio: number, dir: string): Promise<unknown> => Promise.resolve(`${dir}\a.wav`)),
    dragOutPrepare: vi.fn((_request: string, _audio: number): Promise<unknown> => Promise.resolve(null)),
    startDragOut: vi.fn((_audio: number): Promise<unknown> => Promise.resolve(null)),
    pickFolder: vi.fn((_title: string | null): Promise<unknown> => Promise.resolve(null)),
    checkLocationOnline: vi.fn((_id: number): Promise<unknown> => Promise.resolve({ online: false, volume_label: null })),
  };
  const events = {
    modelStatusChanged: event("model-status-changed"),
    libraryChanged: event("library-changed"),
    modelDownloadProgress: event("model-download-progress"),
    engineStateChanged: event("engine-state-changed"),
    preparePackProgress: event("prepare-pack-progress"),
  };
  return { commands, events, listeners };
}

/** The one mock instance shared by `vi.mock("./bindings")` and the tests. */
export const bindings = mockBindings();

/** Emits a backend event to whoever subscribed. */
export function emit(name: string, payload: unknown) {
  bindings.listeners.get(name)?.({ payload });
}
