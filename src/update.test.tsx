import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";

vi.mock("./bindings", async () => {
  const { bindings } = await import("./test-bindings");
  return { commands: bindings.commands, events: bindings.events };
});

import { App } from "./App";
import type { ModelUpdateDto } from "./bindings";
import { device, engine, model, overview } from "./test-fixtures";
import { bindings, emit } from "./test-bindings";
import { useAppStore } from "./store";

const { commands } = bindings;
const initial = useAppStore.getState();

function update(over: Partial<ModelUpdateDto> = {}): ModelUpdateDto {
  return {
    phase: "available",
    dismissed: false,
    active_model_id: "clap",
    active_display_name: "CLAP",
    to_model_id: "clap-v2",
    to_display_name: "CLAP v2",
    download_bytes: 618_000_000,
    roots_total: 3,
    roots_done: 0,
    tracks_left: 0,
    offline_drives: [],
    ...over,
  };
}

/** Boots into the workspace (model ready) with the backend reporting `u`. */
async function boot(u: ModelUpdateDto) {
  commands.modelsOverview.mockResolvedValue(overview(model(["ready", "ready", "ready", "ready"])));
  commands.engineState.mockResolvedValue(engine);
  commands.deviceGet.mockResolvedValue(device);
  commands.modelUpdateState.mockResolvedValue(u);
  render(<App />);
  await waitFor(() => expect(useAppStore.getState().view).toBe("workspace"));
}

beforeEach(() => {
  vi.clearAllMocks();
  bindings.listeners.clear();
  useAppStore.setState(initial, true);
});

describe("model update banner", () => {
  it("offers the update with its size, and only the click starts it", async () => {
    commands.modelUpdateStart.mockResolvedValue(update({ phase: "downloading" }));
    await boot(update());
    expect(await screen.findByText(/Updated model available \(≈ 618 MB\) — your library will be re-indexed/)).toBeTruthy();
    expect(commands.modelUpdateStart).not.toHaveBeenCalled();
    expect(commands.modelDownload).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Update" }));
    await waitFor(() => expect(commands.modelUpdateStart).toHaveBeenCalledTimes(1));
    expect(await screen.findByText(/Downloading/)).toBeTruthy();
  });

  it("hides the prompt after Later", async () => {
    commands.modelUpdateLater.mockResolvedValue(update({ dismissed: true }));
    await boot(update());
    fireEvent.click(await screen.findByRole("button", { name: "Later" }));
    await waitFor(() => expect(commands.modelUpdateLater).toHaveBeenCalled());
    await waitFor(() => expect(screen.queryByText(/Updated model available/)).toBeNull());
  });

  it("follows the backend through re-index, waiting for drives, and switch now", async () => {
    commands.modelUpdateSwitchNow.mockResolvedValue(update({ phase: "none" }));
    await boot(update({ phase: "none" }));
    expect(screen.queryByRole("status")).toBeNull();
    act(() => emit("model-update-changed", { update: update({ phase: "reindexing", roots_done: 1, tracks_left: 1200 }) }));
    expect(await screen.findByText(/1 of 3 folders done, 1,200 tracks to go/)).toBeTruthy();
    act(() =>
      emit("model-update-changed", { update: update({ phase: "waiting_for_drives", roots_done: 2, offline_drives: ["Archive"] }) }),
    );
    expect(await screen.findByText(/Connect Archive to finish/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Switch now" }));
    await waitFor(() => expect(commands.modelUpdateSwitchNow).toHaveBeenCalled());
    await waitFor(() => expect(screen.queryByText(/Connect Archive/)).toBeNull());
  });

  it("shows a refused switch's message", async () => {
    commands.modelUpdateSwitchNow.mockRejectedValue({ kind: "invalid_argument", message: "the library is still being re-indexed with the new model" });
    await boot(update({ phase: "waiting_for_drives", roots_done: 3 }));
    fireEvent.click(await screen.findByRole("button", { name: "Switch now" }));
    await waitFor(() => expect(useAppStore.getState().error).toMatch(/still being re-indexed/));
  });
});
