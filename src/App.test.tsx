import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";

const overview = {
  default_model_id: "m",
  models_dir: "C:\\models",
  token_set: false,
  models: [
    {
      id: "m",
      display_name: "Test model",
      revision: "r",
      total_size: 10,
      bytes_to_download: 10,
      state: "missing",
      files: [],
    },
  ],
};
const engine = {
  phase: "no_model",
  stage: null,
  message: null,
  model_id: "m",
  device: null,
  indexed_audio: 0,
  indexed_windows: 0,
};
const listen = vi.fn(() => Promise.resolve(() => {}));

vi.mock("./bindings", () => ({
  commands: {
    modelsOverview: () => Promise.resolve(overview),
    engineState: () => Promise.resolve(engine),
  },
  events: {
    modelStatusChanged: { listen: () => listen() },
    engineStateChanged: { listen: () => listen() },
  },
}));

import { App } from "./App";

describe("App", () => {
  it("renders the app title", () => {
    render(<App />);
    expect(screen.getByRole("heading", { name: "VibeCheck" })).toBeTruthy();
  });

  it("shows the model status the backend reports", async () => {
    render(<App />);
    const status = await screen.findByTestId("model-status");
    expect(status.textContent).toContain("Test model");
    expect(status.textContent).toContain("missing");
    expect((await screen.findByTestId("engine-state")).textContent).toContain("no_model");
  });
});
