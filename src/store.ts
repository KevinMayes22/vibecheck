import { create } from "zustand";

/** Mirror of backend state. Render-only: no business logic lives here. */
interface AppState {
  ready: boolean;
  setReady: (ready: boolean) => void;
}

export const useAppStore = create<AppState>((set) => ({
  ready: true,
  setReady: (ready) => set({ ready }),
}));
