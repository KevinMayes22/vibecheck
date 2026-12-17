import { create } from "zustand";

/** What the toast is about, so its icon matches: a drive that is not connected, a failure, or plain news. */
export type ToastTone = "offline" | "error" | "info";

export interface ToastMessage {
  id: number;
  text: string;
  tone: ToastTone;
}

interface ToastState {
  toast: ToastMessage | null;
  /** Shows one message (replacing any current one). The Toaster component dismisses it after a few seconds. */
  show: (text: string, tone?: ToastTone) => void;
  dismiss: () => void;
}

let nextId = 1;

/** The single bottom-right toast. Shared by search (offline rows) and the player. */
export const useToastStore = create<ToastState>((set) => ({
  toast: null,
  show: (text, tone = "info") => set({ toast: { id: nextId++, text, tone } }),
  dismiss: () => set({ toast: null }),
}));
