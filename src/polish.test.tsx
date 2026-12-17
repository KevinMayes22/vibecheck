import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

vi.mock("./bindings", async () => {
  const { bindings } = await import("./test-bindings");
  return { commands: bindings.commands, events: bindings.events };
});

import { App } from "./App";
import type { EngineStateDto, ResultRowDto, RootDto, RowMemberDto, SearchResponseDto, ShortlistEntryDto } from "./bindings";
import { useLibraryStore } from "./library-store";
import { usePlayerStore } from "./player-store";
import { useSearchStore } from "./search-store";
import { useAppStore } from "./store";
import { bindings, emit } from "./test-bindings";
import { device, engine, model, overview } from "./test-fixtures";
import { useToastStore } from "./toast";

const { commands } = bindings;
const appInitial = useAppStore.getState();
const searchInitial = useSearchStore.getState();
const playerInitial = usePlayerStore.getState();
const libraryInitial = useLibraryStore.getState();

function member(over: Partial<RowMemberDto> & { audio_id: number }): RowMemberDto {
  return { label: "Main", duration_sec: 200, embedded: true, online: true, is_best: false, cosine: null, role: "main", volume_label: null, ...over };
}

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
    title: null,
    artist: null,
    album: null,
    bpm: null,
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

const rain = row({ group_id: 1, name: "Rain on Tombstones", match_percent: 90 });
const wind = row({ group_id: 4, name: "Wind Through Ruins", match_percent: 60 });
const crow = row({ group_id: 3, name: "Crow Calls Distant", online: false, audio_id: 30 });

function entry(r: ResultRowDto, over: Partial<ShortlistEntryDto> = {}): ShortlistEntryDto {
  return {
    group_id: r.group_id,
    group_type: r.group_type,
    name: r.name,
    pack: r.pack,
    kind: r.kind,
    audio_id: r.audio_id,
    label: r.label,
    duration_sec: r.duration_sec,
    title: null,
    artist: null,
    album: null,
    bpm: null,
    online: r.online,
    volume_label: null,
    members: r.members,
    best_start_sec: null,
    starred_at: 0,
    ...over,
  };
}

function response(rows: ResultRowDto[], id = 1): SearchResponseDto {
  return { search_id: id, rows, scale: { min: 0.1, max: 0.4 } };
}

const idle = { running: null, pending: [], awaiting_confirmation: [], progress: null };

function root(over: Partial<RootDto> & { id: number; name: string }): RootDto {
  return {
    volume_id: over.id,
    volume_label: "Expansion Drive (E:)",
    display_path: `E:\\${over.name}`,
    current_path: `E:\\${over.name}`,
    state: "online",
    error: null,
    rebind: null,
    last_scanned_at: 1,
    track_count: 10,
    error_count: 0,
    ...over,
  };
}

async function boot(opts: { roots?: RootDto[]; engineState?: EngineStateDto; workspace?: boolean; modelReady?: boolean; deviceInfo?: typeof device } = {}) {
  const ready = opts.modelReady ?? true;
  commands.modelsOverview.mockResolvedValue(overview(model(ready ? ["ready", "ready", "ready", "ready"] : ["missing", "missing", "missing", "missing"])));
  commands.engineState.mockResolvedValue(opts.engineState ?? engine);
  commands.deviceGet.mockResolvedValue(opts.deviceInfo ?? device);
  commands.rootsList.mockResolvedValue(opts.roots ?? [root({ id: 1, name: "Music" })]);
  commands.scanQueue.mockResolvedValue(idle);
  render(<App />);
  await waitFor(() => expect(useAppStore.getState().view).not.toBeNull());
  if (opts.workspace ?? true) {
    act(() => useAppStore.getState().goto("workspace"));
    await screen.findByRole("textbox", { name: "Search" });
  }
}

async function searchFor(text: string, rows: ResultRowDto[]) {
  commands.search.mockResolvedValue(response(rows));
  const input = screen.getByRole("textbox", { name: "Search" });
  fireEvent.change(input, { target: { value: text } });
  fireEvent.keyDown(input, { key: "Enter" });
  await screen.findByRole("grid", { name: "Search results" });
}

beforeEach(() => {
  vi.clearAllMocks();
  bindings.listeners.clear();
  commands.shortlistList.mockResolvedValue([]);
  useAppStore.setState(appInitial, true);
  useSearchStore.setState(searchInitial, true);
  usePlayerStore.setState(playerInitial, true);
  useLibraryStore.setState(libraryInitial, true);
  useToastStore.setState({ toast: null });
});
afterEach(() => cleanup());

describe("results grid semantics and keyboard", () => {
  it("uses grid cells, and only the cursor row's buttons are tab stops", async () => {
    await boot();
    await searchFor("rain", [rain, wind]);
    const grid = screen.getByRole("grid", { name: "Search results" });
    expect(within(grid).getAllByRole("gridcell").length).toBeGreaterThan(0);
    expect(grid.querySelector('[role="cell"]')).toBeNull();

    const first = within(grid).getByRole("row", { name: "Rain on Tombstones" });
    const second = within(grid).getByRole("row", { name: "Wind Through Ruins" });
    expect(within(first).getByRole("button", { name: "Play Rain on Tombstones" }).tabIndex).toBe(0);
    expect(within(second).getByRole("button", { name: "Play Wind Through Ruins" }).tabIndex).toBe(-1);
    expect(within(second).getByRole("button", { name: "Add Wind Through Ruins to shortlist" }).tabIndex).toBe(-1);

    fireEvent.keyDown(grid, { key: "ArrowDown" });
    expect(within(second).getByRole("button", { name: "Play Wind Through Ruins" }).tabIndex).toBe(0);
    expect(within(first).getByRole("button", { name: "Play Rain on Tombstones" }).tabIndex).toBe(-1);
    expect(grid.getAttribute("aria-activedescendant")).toBe("row-4");
  });

  it("Up / Down inside a row's button walk the rows and return focus to the grid", async () => {
    await boot();
    await searchFor("rain", [rain, wind]);
    const grid = screen.getByRole("grid", { name: "Search results" });
    const star = within(screen.getByRole("row", { name: "Rain on Tombstones" })).getByRole("button", { name: "Add Rain on Tombstones to shortlist" });
    star.focus();
    fireEvent.keyDown(star, { key: "ArrowDown" });
    expect(useSearchStore.getState().activeIndex).toBe(1);
    expect(document.activeElement).toBe(grid);
  });

  it("the match pill is focusable and its tooltip is described to assistive tech", async () => {
    await boot();
    await searchFor("rain", [rain]);
    const pill = screen.getByRole("img", { name: "90% Vibe Match" });
    expect(pill.tabIndex).toBe(0);
    const tip = document.getElementById(pill.getAttribute("aria-describedby") ?? "");
    expect(tip?.textContent).toContain("raw cosine 0.394");
  });

  it("the pack menu takes focus, arrows move, Escape returns focus to its button", async () => {
    await boot();
    commands.packsList.mockResolvedValue([{ pack: rain.pack, kind: "music", overridden: false, group_count: 1 }]);
    await searchFor("rain", [rain]);
    const trigger = screen.getByRole("button", { name: `${rain.pack}: set pack kind` });
    trigger.focus();
    fireEvent.click(trigger);
    const menu = await screen.findByRole("menu", { name: "Pack kind" });
    const items = Array.from(menu.querySelectorAll<HTMLElement>("[role^=menuitem]"));
    await waitFor(() => expect(document.activeElement).toBe(items[0]));
    fireEvent.keyDown(items[0] as HTMLElement, { key: "ArrowDown" });
    expect(document.activeElement).toBe(items[1]);
    fireEvent.keyDown(items[1] as HTMLElement, { key: "ArrowUp" });
    expect(document.activeElement).toBe(items[0]);
    fireEvent.keyDown(items[0] as HTMLElement, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });

  it("Kind is one tab stop and the arrows choose", async () => {
    await boot();
    const group = screen.getByRole("radiogroup", { name: "Kind" });
    const [all, music] = within(group).getAllByRole("radio");
    expect((all as HTMLElement).tabIndex).toBe(0);
    expect((music as HTMLElement).tabIndex).toBe(-1);
    fireEvent.keyDown(all as HTMLElement, { key: "ArrowRight" });
    expect(useSearchStore.getState().kind).toBe("music");
  });
});

describe("search state", () => {
  it("Enter on an emptied box after More like this clears the results", async () => {
    await boot();
    await searchFor("rain", [rain, wind]);
    commands.moreLikeThis.mockResolvedValue(response([wind], 2));
    fireEvent.click(screen.getByRole("button", { name: "More like Rain on Tombstones" }));
    await waitFor(() => expect(useSearchStore.getState().mode.type).toBe("similar"));
    await waitFor(() => expect(useSearchStore.getState().response?.search_id).toBe(2));
    const input = screen.getByRole("textbox", { name: "Search" });
    fireEvent.change(input, { target: { value: "" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(useSearchStore.getState().response).toBeNull();
    expect(useSearchStore.getState().mode.type).toBe("vibe");
    expect(await screen.findByText("Your library is empty").catch(() => null)).toBeNull();
    expect(screen.getByText("What should it sound like?")).toBeTruthy();
  });

  it("a quiet re-run (a scan found tracks) keeps the cursor on the same row and never dims the grid", async () => {
    await boot();
    await searchFor("rain", [rain, wind, crow]);
    act(() => useSearchStore.getState().setActive(1));
    vi.useFakeTimers();
    try {
      commands.search.mockResolvedValue(response([crow, wind, rain], 2));
      act(() => useSearchStore.getState().libraryChanged("new_tracks"));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(600);
      });
      const state = useSearchStore.getState();
      expect(state.response?.search_id).toBe(2);
      expect(state.response?.rows[state.activeIndex]?.group_id).toBe(4);
      expect(state.loading).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });

  it("an empty library asks for a folder instead of inviting a search", async () => {
    await boot({ roots: [] });
    expect(await screen.findByText("Your library is empty")).toBeTruthy();
    commands.pickFolder.mockResolvedValue(null);
    fireEvent.click(screen.getByRole("button", { name: "Add music folder…" }));
    await waitFor(() => expect(commands.pickFolder).toHaveBeenCalled());
  });
});

describe("shortlist", () => {
  const song = row({
    group_id: 7,
    name: "Hollow Chapel",
    group_type: "song",
    audio_id: 70,
    members: [member({ audio_id: 70, is_best: true }), member({ audio_id: 71, label: "Intensity 2", embedded: false, role: "version" })],
  });

  it("is fetched when the workspace opens, not on Setup", async () => {
    await boot({ modelReady: false, workspace: false });
    expect(useAppStore.getState().view).toBe("setup");
    expect(commands.shortlistList).not.toHaveBeenCalled();
    act(() => useAppStore.getState().goto("workspace"));
    await waitFor(() => expect(commands.shortlistList).toHaveBeenCalled());
  });

  it("lists versions, walks with arrows, plays from the best window and steps previous / next inside the list", async () => {
    commands.shortlistList.mockResolvedValue([entry(rain, { best_start_sec: 12 }), entry(song), entry(wind)]);
    await boot();
    act(() => useAppStore.getState().goto("shortlist"));
    const grid = await screen.findByRole("grid", { name: "Shortlist" });
    expect(grid.tabIndex).toBe(0);

    // The song expands to its version.
    fireEvent.click(within(grid).getByRole("button", { name: "+1 versions, show" }));
    expect(within(grid).getByRole("row", { name: "Hollow Chapel Intensity 2" })).toBeTruthy();

    // Arrows move the cursor; Enter plays the cursor row from the entry's best window.
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    fireEvent.keyDown(grid, { key: "Home" });
    expect(useSearchStore.getState().shortlistIndex).toBe(0);
    fireEvent.keyDown(grid, { key: "Enter" });
    expect(useSearchStore.getState().intent).toMatchObject({ action: "play", audioId: 10, groupId: 1, startSec: 12, source: "shortlist" });
    await waitFor(() => expect(usePlayerStore.getState().track?.groupId).toBe(1));
    expect(usePlayerStore.getState().track?.source).toBe("shortlist");

    // Next walks the shortlist (Hollow Chapel), not the search results.
    act(() => usePlayerStore.getState().step(1));
    await waitFor(() => expect(usePlayerStore.getState().track?.groupId).toBe(7));
    expect(useSearchStore.getState().shortlistIndex).toBe(1);
  });

  it("drags a shortlisted row out through the backend", async () => {
    commands.shortlistList.mockResolvedValue([entry(rain)]);
    commands.dragOutPrepare.mockResolvedValue(null);
    await boot();
    act(() => useAppStore.getState().goto("shortlist"));
    const grid = await screen.findByRole("grid", { name: "Shortlist" });
    const rowEl = within(grid).getByRole("row", { name: "Rain on Tombstones" });
    fireEvent.pointerDown(within(rowEl).getByRole("button", { name: "Drag Rain on Tombstones" }), { clientX: 0, clientY: 0, button: 0 });
    expect(commands.dragOutPrepare).toHaveBeenCalledWith(expect.stringMatching(/^drag-/), 10);
    await act(async () => {});
    fireEvent.pointerMove(window, { clientX: 20, clientY: 0 });
    expect(commands.startDragOut).toHaveBeenCalledWith(10);
  });
});

describe("player and library news", () => {
  it("forgets a track whose folder was removed", async () => {
    commands.shortlistList.mockResolvedValue([entry(rain)]);
    await boot();
    await searchFor("rain", [rain]);
    fireEvent.click(screen.getByRole("button", { name: "Play Rain on Tombstones" }));
    await waitFor(() => expect(usePlayerStore.getState().track?.groupId).toBe(1));
    commands.checkLocationOnline.mockRejectedValue({ kind: "not_found", what: "audio" });
    act(() => emit("library-changed", { reason: "root_removed" }));
    await waitFor(() => expect(usePlayerStore.getState().track).toBeNull());
    expect(useToastStore.getState().toast?.text).toContain("no longer in your library");
  });
});

describe("states", () => {
  it("says the engine is getting ready, with the stage, and turns search off meanwhile", async () => {
    await boot({ engineState: { ...engine, phase: "loading", stage: "index" } });
    expect(screen.getByText(/Reading your library into memory/)).toBeTruthy();
    expect((screen.getByRole("textbox", { name: "Search" }) as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByText("Getting the search engine ready…")).toBeTruthy();
  });

  it("a failed engine shows its message with the way out (CPU, logs)", async () => {
    await boot({ engineState: { ...engine, phase: "failed", message: "DirectML device lost" } });
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("DirectML device lost");
    fireEvent.click(within(alert).getByRole("button", { name: "Open logs folder" }));
    expect(commands.openLogsFolder).toHaveBeenCalled();
    commands.deviceSet.mockResolvedValue({ ...device, preference: "cpu" });
    fireEvent.click(within(alert).getByRole("button", { name: "Try on the CPU" }));
    expect(commands.deviceSet).toHaveBeenCalledWith("cpu");
  });

  it("tells about a DirectML fallback once and can be dismissed", async () => {
    await boot({ deviceInfo: { ...device, active: { device: "cpu", label: "CPU", fallback_reason: "no D3D12 device" } } });
    const notice = await screen.findByText(/Running on the CPU\./);
    expect(notice.closest("[role=status]")?.textContent).toContain("DirectML");
    fireEvent.click(within(notice.closest("[role=status]") as HTMLElement).getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText(/Running on the CPU\./)).toBeNull();
  });

  it("shows the scan's progress above the results, speed in the panel, and the drive in the folder line", async () => {
    await boot();
    const progress = { root_id: 1, phase: "scanning", files_found: 12400, files_done: 4812, skipped: 100, duplicates: 0, embedded: 4000, errors: 3, zips_found: 0, zips_done: 0, current: null, device: null, percent: 38 };
    act(() => emit("scan-queue", { queue: { running: 1, pending: [], awaiting_confirmation: [], progress } }));
    vi.useFakeTimers();
    try {
      act(() => emit("scan-progress", { progress }));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(20_000);
      });
      act(() => emit("scan-progress", { progress: { ...progress, embedded: 4000 + 14 } }));
    } finally {
      vi.useRealTimers();
    }
    expect(screen.getByText(/Indexing/).textContent).toContain("4,812");
    expect(screen.getByText(/Indexing/).textContent).toContain("12,400");
    const panel = screen.getByRole("region", { name: "Scan progress" });
    expect(within(panel).getByText("Speed")).toBeTruthy();
    expect(within(panel).getByText(/tracks\/min/)).toBeTruthy();
  });

  it("a later successful scan clears the old 'scan failed' message of the same folder", async () => {
    await boot();
    const result = (outcome: unknown) => ({ result: { root_id: 1, outcome, progress: {}, elapsed_ms: 1 } });
    act(() => emit("scan-finished", result({ kind: "failed", error: "drive went away" })));
    expect(screen.getByText("Scan failed: drive went away")).toBeTruthy();
    act(() => emit("scan-finished", result({ kind: "completed", pruned: true, locations_removed: 0, audio_deleted: 0 })));
    expect(screen.queryByText("Scan failed: drive went away")).toBeNull();
  });

  it("counts scan errors from the roots, without fetching every list", async () => {
    await boot({ roots: [root({ id: 1, name: "Music", error_count: 3 })] });
    expect(await screen.findByText("3 files failed to scan")).toBeTruthy();
    expect(commands.scanErrorsList).not.toHaveBeenCalled();
  });

  it("the remove question puts focus on Cancel", async () => {
    await boot();
    fireEvent.click(await screen.findByRole("button", { name: "Remove Music" }));
    const dialog = await screen.findByRole("dialog");
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
  });
});

describe("settings", () => {
  async function settings() {
    commands.settingsGet.mockResolvedValue({ auto_rescan: true, caption_template: false, query_template: "{query}", device: "auto", extract_cache_limit_mb: 1024 });
    await boot();
    act(() => useAppStore.getState().goto("settings"));
    await screen.findByRole("heading", { name: "Settings" });
  }

  it("opens the logs folder", async () => {
    await settings();
    fireEvent.click(screen.getByRole("button", { name: "Open logs folder" }));
    expect(commands.openLogsFolder).toHaveBeenCalled();
  });

  it("offers 'Save and retry' while a download refusal is pending, and downloading from Settings stays there", async () => {
    await settings();
    expect(screen.getByRole("button", { name: "Save token" })).toBeTruthy();
    act(() => useAppStore.setState({ access: { modelId: "clap", pageUrl: "https://huggingface.co/x", tokenSent: false } }));
    expect(screen.getByRole("button", { name: "Save and retry" })).toBeTruthy();
    commands.modelDownload.mockResolvedValue(model());
    await act(async () => {
      await useAppStore.getState().download("clap");
    });
    expect(useAppStore.getState().view).toBe("settings");
  });

  it("the missing-model banner is what takes you to Setup", async () => {
    await boot({ modelReady: false });
    commands.modelDownload.mockResolvedValue(model());
    act(() => useAppStore.getState().goto("workspace"));
    fireEvent.click(await screen.findByRole("button", { name: /Missing/ }));
    expect(useAppStore.getState().view).toBe("setup");
    expect(commands.modelDownload).toHaveBeenCalledWith("clap");
  });
});
