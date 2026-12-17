import { create } from "zustand";
import { commands, events } from "./bindings";
import type { AppError, EngineStateDto, ModelsOverviewDto } from "./bindings";

/** Mirror of backend state. Render-only: no business logic lives here. */
interface AppState {
  overview: ModelsOverviewDto | null;
  engine: EngineStateDto | null;
  error: string | null;
  /** Reads the backend state once and keeps mirroring its events. Returns the unsubscribe function. */
  connect: () => Promise<() => void>;
}

function describe(error: unknown): string {
  if (typeof error === "object" && error !== null && "kind" in error) {
    const e = error as AppError;
    return "message" in e ? e.message : e.kind;
  }
  return String(error);
}

export const useAppStore = create<AppState>((set) => ({
  overview: null,
  engine: null,
  error: null,
  connect: async () => {
    const unlisten = await Promise.all([
      events.modelStatusChanged.listen(() => {
        void commands.modelsOverview().then((overview) => set({ overview }));
      }),
      events.engineStateChanged.listen((e) => set({ engine: e.payload.state })),
    ]);
    try {
      const [overview, engine] = await Promise.all([commands.modelsOverview(), commands.engineState()]);
      set({ overview, engine, error: null });
    } catch (error) {
      set({ error: describe(error) });
    }
    return () => unlisten.forEach((u) => u());
  },
}));
