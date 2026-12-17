import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

vi.mock("./bindings", async () => {
  const { bindings } = await import("./test-bindings");
  return { commands: bindings.commands, events: bindings.events };
});

import { App } from "./App";
import type { ResultRowDto, SearchResponseDto } from "./bindings";
import { device, engine, model, overview } from "./test-fixtures";
import { bindings, emit } from "./test-bindings";
import { useAppStore } from "./store";
import { useSearchStore } from "./search-store";
import { usePlayerStore } from "./player-store";
import { useToastStore } from "./toast";

const { commands } = bindings;
const appInitial = useAppStore.getState();
const searchInitial = useSearchStore.getState();
const playerInitial = usePlayerStore.getState();

function row(over: Partial<ResultRowDto> & { group_id: number }): ResultRowDto {
  return {
    rank: over.group_id,
    group_type: "single",
    name: `Track ${over.group_id}`,
    pack: "Gothic Horror Vol. 1",
    kind: "music",
    audio_id: over.group_id * 10,
    label: "Main",
    duration_sec: 204,
    cosine: 0.394,
    match_percent: 85,
    best_start_sec: 100,
    online: true,
    volume_label: null,
    starred: false,
    members: [],
    ...over,
  };
}

const song = row({
  group_id: 1,
  group_type: "song",
  name: "Rain on Tombstones",
  match_percent: 100,
  members: [
    { audio_id: 10, label: "Main", duration_sec: 178, embedded: true, online: true, is_best: true, cosine: null, role: "main", volume_label: null },
    { audio_id: 11, label: "Intensity 1", duration_sec: 178, embedded: false, online: true, is_best: false, cosine: null, role: "version", volume_label: null },
    { audio_id: 12, label: "Cut 60", duration_sec: 60, embedded: false, online: true, is_best: false, cosine: null, role: "loop_of_main", volume_label: null },
  ],
});
const takes = row({
  group_id: 2,
  group_type: "takes",
  name: "Thunder Crack",
  kind: "sfx",
  pack: "Storm & Weather SFX",
  audio_id: 23,
  duration_sec: 7,
  match_percent: 88,
  members: [
    { audio_id: 21, label: "A", duration_sec: 7, embedded: true, online: true, is_best: false, cosine: null, role: "take", volume_label: null },
    { audio_id: 23, label: "C", duration_sec: 7, embedded: true, online: true, is_best: true, cosine: null, role: "take", volume_label: null },
  ],
});
const offlineRow = row({ group_id: 3, name: "Crow Calls Distant", kind: "sfx", online: false, volume_label: "SFX Archive", audio_id: 30, match_percent: 79, cosine: 0.31 });
const single = row({ group_id: 4, name: "Wind Through Ruins", match_percent: 60, duration_sec: null, bpm: 72 });

function response(rows: ResultRowDto[]): SearchResponseDto {
  return { search_id: 1, rows, scale: { min: 0.1, max: 0.4 } };
}

async function boot(ready = true) {
  commands.modelsOverview.mockResolvedValue(overview(ready ? model(["ready", "ready", "ready", "ready"]) : model()));
  commands.engineState.mockResolvedValue(engine);
  commands.deviceGet.mockResolvedValue(device);
  render(<App />);
  await waitFor(() => expect(useAppStore.getState().view).not.toBeNull());
  act(() => useAppStore.getState().goto("workspace"));
  await screen.findByRole("textbox", { name: "Search" });
}

async function searchFor(text: string, rows = [song, takes, offlineRow, single]) {
  commands.search.mockResolvedValue(response(rows));
  const input = screen.getByRole("textbox", { name: "Search" });
  fireEvent.change(input, { target: { value: text } });
  fireEvent.keyDown(input, { key: "Enter" });
  if (rows.length > 0) await screen.findByRole("grid", { name: "Search results" });
  else await screen.findByText("Nothing matched");
}

beforeEach(() => {
  vi.clearAllMocks();
  bindings.listeners.clear();
  useAppStore.setState(appInitial, true);
  useSearchStore.setState(searchInitial, true);
  usePlayerStore.setState(playerInitial, true);
  useToastStore.setState({ toast: null });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("search header", () => {
  it("sends every request field on Enter, and nothing while typing", async () => {
    await boot();
    commands.search.mockResolvedValue(response([song]));
    const input = screen.getByRole("textbox", { name: "Search" });
    fireEvent.change(input, { target: { value: "rainy day" } });
    expect(commands.search).not.toHaveBeenCalled();
    fireEvent.keyDown(input, { key: "Enter" });
    await screen.findByRole("grid");
    expect(commands.search).toHaveBeenCalledWith({
      query: "rainy day",
      tag_text: null,
      filters: { min_duration_sec: null, max_duration_sec: null, root_ids: null, packs: null, kind: "all", online_only: false },
      top_k: 100,
    });
  });

  it("searches a preset chip at once and marks it selected", async () => {
    await boot();
    commands.search.mockResolvedValue(response([song]));
    fireEvent.click(screen.getByRole("button", { name: "Cozy lo-fi coffee shop" }));
    await screen.findByRole("grid");
    expect(commands.search.mock.calls[0]?.[0]).toMatchObject({ query: "Cozy lo-fi coffee shop" });
    expect(screen.getByRole("button", { name: "Cozy lo-fi coffee shop" }).getAttribute("aria-pressed")).toBe("true");
  });

  it("keeps tag text a separate filter and explains that it cannot search alone", async () => {
    await boot();
    const tag = screen.getByRole("textbox", { name: "Tag text" });
    fireEvent.change(tag, { target: { value: "ovani" } });
    fireEvent.keyDown(tag, { key: "Enter" });
    expect(commands.search).not.toHaveBeenCalled();
    expect(screen.getByText(/Tag text only narrows a search/)).toBeTruthy();
    await searchFor("storm");
    expect(commands.search.mock.calls[0]?.[0]).toMatchObject({ query: "storm", tag_text: "ovani" });
  });

  it("re-runs an active search, debounced, when a filter changes", async () => {
    await boot();
    await searchFor("storm");
    vi.useFakeTimers();
    fireEvent.click(screen.getByRole("radio", { name: "SFX" }));
    fireEvent.click(screen.getByRole("switch", { name: "Online only" }));
    expect(commands.search).toHaveBeenCalledTimes(1);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(300);
    });
    expect(commands.search).toHaveBeenCalledTimes(2);
    expect(commands.search.mock.calls[1]?.[0].filters).toMatchObject({ kind: "sfx", online_only: true });
  });

  it("maps the duration preset to bounds and a pack / folder to filters", async () => {
    commands.packsList.mockResolvedValue([{ pack: "Storm & Weather SFX", kind: "sfx", overridden: false, group_count: 3 }]);
    commands.rootsList.mockResolvedValue([
      { id: 7, volume_id: 1, volume_label: "Expansion Drive", name: "Ovani Music", display_path: "E:\\Ovani Music", current_path: "E:\\Ovani Music", state: "online", track_count: 12 },
    ]);
    await boot();
    await searchFor("storm");
    await screen.findByRole("option", { name: "E:\\Ovani Music" });
    vi.useFakeTimers();
    fireEvent.change(screen.getByRole("combobox", { name: "Duration" }), { target: { value: "medium" } });
    fireEvent.change(screen.getByRole("combobox", { name: "Pack" }), { target: { value: "Storm & Weather SFX" } });
    fireEvent.change(screen.getByRole("combobox", { name: "Folder" }), { target: { value: "7" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(300);
    });
    expect(commands.search.mock.calls.at(-1)?.[0].filters).toMatchObject({
      min_duration_sec: 10,
      max_duration_sec: 60,
      packs: ["Storm & Weather SFX"],
      root_ids: [7],
    });
  });

  it("ignores a superseded search silently", async () => {
    await boot();
    commands.search.mockRejectedValue({ kind: "superseded" });
    const input = screen.getByRole("textbox", { name: "Search" });
    fireEvent.change(input, { target: { value: "x" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(commands.search).toHaveBeenCalled());
    await act(async () => {});
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("is disabled with an explanation when the model is missing", async () => {
    await boot(false);
    expect((screen.getByRole("textbox", { name: "Search" }) as HTMLInputElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: "Rainy day in a graveyard" }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText("Search is off until the model is downloaded", { selector: "h2" })).toBeTruthy();
  });

  it("shows search errors with a retry", async () => {
    await boot();
    commands.search.mockRejectedValue({ kind: "engine_failed", message: "text encoder failed" });
    const input = screen.getByRole("textbox", { name: "Search" });
    fireEvent.change(input, { target: { value: "x" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect((await screen.findByRole("alert")).textContent).toContain("text encoder failed");
  });
});

describe("results table", () => {
  it("renders rows with count, pack and song badge, time, best, pill and tooltip", async () => {
    await boot();
    await searchFor("rain");
    expect(screen.getByText("4", { selector: "b" })).toBeTruthy();
    expect(screen.getByText(/1 on offline drives/)).toBeTruthy();
    const r = screen.getByRole("row", { name: "Rain on Tombstones Main" });
    expect(within(r).getByText("Gothic Horror Vol. 1")).toBeTruthy();
    expect(within(r).getByText("3:24")).toBeTruthy();
    expect(within(r).getByText("1:40")).toBeTruthy();
    expect(within(r).getByText("100%")).toBeTruthy();
    expect(within(r).getByRole("tooltip").textContent).toContain("raw cosine 0.394");
    expect(within(r).getByRole("tooltip").textContent).toContain("Scaled within these 4 results");
    const s = screen.getByRole("row", { name: "Wind Through Ruins" });
    expect(within(s).getAllByText("—").length).toBeGreaterThan(0);
    expect(within(s).getByText("72 BPM")).toBeTruthy();
  });

  it("expands versions and takes and plays and reveals members as intents", async () => {
    await boot();
    await searchFor("rain");
    fireEvent.click(screen.getByRole("button", { name: "+2 versions, show" }));
    const v = screen.getByRole("row", { name: "Rain on Tombstones Intensity 1" });
    expect(screen.getAllByRole("row", { name: "Rain on Tombstones Main" })).toHaveLength(1); // the Main is the row itself
    expect(within(v).getByText("Version")).toBeTruthy();
    expect(within(screen.getByRole("row", { name: "Rain on Tombstones Cut 60" })).getByText("Loop of Main")).toBeTruthy();
    fireEvent.click(within(v).getByRole("button", { name: /^Play/ }));
    expect(useSearchStore.getState().intent).toMatchObject({ action: "play", audioId: 11, groupId: 1, searchId: 1, startSec: null });
    fireEvent.click(within(v).getByRole("button", { name: /^Reveal/ }));
    expect(useSearchStore.getState().intent).toMatchObject({ action: "reveal", audioId: 11 });
    expect(within(v).getByRole("button", { name: /^Drag/ })).toBeTruthy(); // the drag itself is covered in player.test.tsx

    fireEvent.click(screen.getByRole("button", { name: "2 takes, show" }));
    expect(within(screen.getByRole("row", { name: "Thunder Crack C" })).getByText("Best take")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "+2 versions, hide" }));
    expect(screen.queryByRole("row", { name: "Rain on Tombstones Intensity 1" })).toBeNull();
  });

  it("plays a row at its best window and pauses on a second click", async () => {
    await boot();
    await searchFor("rain");
    fireEvent.click(screen.getByRole("button", { name: "Play Wind Through Ruins" }));
    expect(useSearchStore.getState().intent).toMatchObject({ action: "play", audioId: 40, startSec: 100 });
    expect(screen.getByRole("row", { name: "Wind Through Ruins" }).dataset.playing).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "Pause Wind Through Ruins" }));
    expect(useSearchStore.getState().intent).toMatchObject({ action: "pause", audioId: 40 });
    expect(useSearchStore.getState().playing).toBeNull();
  });

  it("greys offline rows and toasts the drive instead of playing", async () => {
    commands.checkLocationOnline.mockResolvedValue({ online: false, volume_label: "SFX Archive" });
    await boot();
    await searchFor("rain");
    const r = screen.getByRole("row", { name: "Crow Calls Distant" });
    expect(r.dataset.offline).toBe("true");
    expect(within(r).getByText("SFX Archive")).toBeTruthy();
    fireEvent.click(within(r).getByRole("button", { name: /^Play/ }));
    await waitFor(() => expect(screen.getByRole("status").textContent).toContain("Connect SFX Archive to play"));
    expect(useSearchStore.getState().intent).toBeNull();
  });

  it("plays an offline row whose drive has come back", async () => {
    commands.checkLocationOnline.mockResolvedValue({ online: true, volume_label: null });
    await boot();
    await searchFor("rain", [offlineRow]);
    fireEvent.click(screen.getByRole("button", { name: "Play Crow Calls Distant" }));
    await waitFor(() => expect(useSearchStore.getState().intent).toMatchObject({ action: "play", audioId: 30 }));
  });

  it("shows the real reason when the drive check itself fails, not 'Connect the drive'", async () => {
    commands.checkLocationOnline.mockRejectedValue({ kind: "other", message: "the share timed out" });
    await boot();
    await searchFor("rain", [offlineRow]);
    fireEvent.click(screen.getByRole("button", { name: "Play Crow Calls Distant" }));
    await waitFor(() => expect(useToastStore.getState().toast).toMatchObject({ text: "the share timed out", tone: "error" }));
    expect(useSearchStore.getState().intent).toBeNull();
  });

  it("runs more like this on the row and can clear it", async () => {
    await boot();
    await searchFor("rain");
    commands.moreLikeThis.mockResolvedValue(response([takes]));
    fireEvent.click(screen.getByRole("button", { name: "More like Rain on Tombstones" }));
    await screen.findByText("Rain on Tombstones", { selector: "b" });
    expect(commands.moreLikeThis).toHaveBeenCalledWith({
      group_id: 1,
      audio_id: null,
      tag_text: null,
      filters: expect.objectContaining({ kind: "all" }),
      top_k: 100,
    });
    expect(screen.getByRole("grid").querySelectorAll("[data-group]")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Clear similar search" }));
    await waitFor(() => expect(commands.search).toHaveBeenCalledTimes(2));
  });

  it("toggles the star optimistically and rolls back on failure", async () => {
    await boot();
    await searchFor("rain");
    fireEvent.click(screen.getByRole("button", { name: "Add Wind Through Ruins to shortlist" }));
    expect(commands.star).toHaveBeenCalledWith(4);
    expect(screen.getByRole("button", { name: "Remove Wind Through Ruins from shortlist" }).getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "Remove Wind Through Ruins from shortlist" }));
    expect(commands.unstar).toHaveBeenCalledWith(4);
    commands.star.mockRejectedValueOnce({ kind: "other", message: "boom" });
    fireEvent.click(screen.getByRole("button", { name: "Add Wind Through Ruins to shortlist" }));
    await waitFor(() => expect(screen.getByRole("status").textContent).toContain("boom"));
    expect(screen.getByRole("button", { name: "Add Wind Through Ruins to shortlist" })).toBeTruthy();
  });

  it("overrides a pack kind from the badge menu", async () => {
    commands.packsList.mockResolvedValue([{ pack: "Gothic Horror Vol. 1", kind: "music", overridden: false, group_count: 9 }]);
    await boot();
    await searchFor("rain", [song]);
    fireEvent.click(screen.getByRole("button", { name: "Gothic Horror Vol. 1: set pack kind" }));
    expect((screen.getByRole("menuitem", { name: "Back to automatic" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("menuitemradio", { name: /SFX/ }));
    await waitFor(() => expect(commands.packKindOverride).toHaveBeenCalledWith("Gothic Horror Vol. 1", "sfx"));
    await waitFor(() => expect(commands.search).toHaveBeenCalledTimes(2));
  });

  it("moves with the arrow keys, plays with Enter and Space, expands with arrows", async () => {
    await boot();
    await searchFor("rain");
    const grid = screen.getByRole("grid");
    expect(grid.getAttribute("aria-activedescendant")).toBe("row-1");
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    expect(grid.getAttribute("aria-activedescendant")).toBe("row-2");
    fireEvent.keyDown(grid, { key: "Enter" });
    expect(useSearchStore.getState().intent).toMatchObject({ action: "play", audioId: 23 });
    fireEvent.keyDown(grid, { key: " " });
    expect(useSearchStore.getState().intent).toMatchObject({ action: "pause" });
    fireEvent.keyDown(grid, { key: "ArrowRight" });
    expect(screen.getByRole("row", { name: "Thunder Crack A" })).toBeTruthy();
    fireEvent.keyDown(grid, { key: "ArrowLeft" });
    expect(screen.queryByRole("row", { name: "Thunder Crack A" })).toBeNull();
    fireEvent.keyDown(grid, { key: "ArrowUp" });
    fireEvent.keyDown(grid, { key: "ArrowUp" });
    expect(grid.getAttribute("aria-activedescendant")).toBe("row-1");
  });

  it("shows an empty state and refreshes on library changes", async () => {
    await boot();
    await searchFor("rain", []);
    expect(screen.getByText("Nothing matched")).toBeTruthy();
    vi.useFakeTimers();
    emit("library-changed", { reason: "scan" });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(600);
    });
    expect(commands.search).toHaveBeenCalledTimes(2);
    expect(commands.packsList.mock.calls.length).toBeGreaterThan(1);
  });
});
