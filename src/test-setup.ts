import { afterEach, vi } from "vitest";
import { cleanup } from "@testing-library/react";

// jsdom has no media pipeline: the player's `<audio>` needs these to exist.
Object.defineProperty(window.HTMLMediaElement.prototype, "play", { configurable: true, value: vi.fn(() => Promise.resolve()) });
Object.defineProperty(window.HTMLMediaElement.prototype, "pause", { configurable: true, value: vi.fn() });
Object.defineProperty(window.HTMLMediaElement.prototype, "load", { configurable: true, value: vi.fn() });
// `convertFileSrc` asks Tauri's runtime: answer like the asset protocol does on Windows.
(window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
  convertFileSrc: (path: string, protocol = "asset") => `http://${protocol}.localhost/${encodeURIComponent(path)}`,
};

afterEach(() => cleanup());
