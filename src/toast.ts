import { create } from "zustand";

export interface ToastMessage {
  id: number;
  text: string;
}

interface ToastState {
  toast: ToastMessage | null;
  /** Shows one message (replacing any current one). The Toaster component dismisses it after a few seconds. */
  show: (text: string) => void;
  dismiss: () => void;
}

let nextId = 1;

/** The single bottom-right toast. Shared by search (offline rows) and the player. */
export const useToastStore = create<ToastState>((set) => ({
  toast: null,
  show: (text) => set({ toast: { id: nextId++, text } }),
  dismiss: () => set({ toast: null }),
}));
