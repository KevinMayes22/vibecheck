import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

vi.mock("./bindings", async () => {
  const { bindings } = await import("./test-bindings");
  return { commands: bindings.commands, events: bindings.events };
});

import { App } from "./App";
import type { ResultRowDto, SearchResponseDto, ShortlistEntryDto } from "./bindings";
import { device, engine, model, overview } from "./test-fixtures";
import { bindings } from "./test-bindings";
import { useAppStore } from "./store";
import { useSearchStore } from "./search-store";
import { usePlayerStore } from "./player-store";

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
    starred: false,
    members: [],
    ...over,
  };
}

const rain = row({ group_id: 1, name: "Rain on Tombstones", match_percent: 90 });
const wind = row({ group_id: 4, name: "Wind Through Ruins", match_percent: 60, duration_sec: null, bpm: 72 });
const crow = row({ group_id: 3, name: "Crow Calls Distant", kind: "sfx", online: false, audio_id: 30, match_percent: 79 });
const library = [rain, wind, crow];

/** The backend's shortlist: the starred entries, most recently starred first. */
let saved: ShortlistEntryDto[] = [];
function entryOf(r: ResultRowDto): ShortlistEntryDto {
  return {
    group_id: r.group_id,
    group_type: r.group_type,
    name: r.name,
    pack: r.pack,
    kind: r.kind,
    audio_id: r.audio_id,
    label: r.label,
    duration_sec: r.duration_sec,
    bpm: r.bpm,
    online: r.online,
    volume_label: r.online ? null : "SFX Archive",
    members: r.members,
    best_start_sec: null,
    starred_at: 0,
  };
}

function response(rows: ResultRowDto[]): SearchResponseDto {
  return { search_id: 1, rows, scale: { min: 0.1, max: 0.4 } };
}

async function boot() {
  commands.modelsOverview.mockResolvedValue(overview(model(["ready", "ready", "ready", "ready"])));
  commands.engineState.mockResolvedValue(engine);
  commands.deviceGet.mockResolvedValue(device);
  render(<App />);
  await waitFor(() => expect(useAppStore.getState().view).not.toBeNull());
  act(() => useAppStore.getState().goto("workspace"));
  await screen.findByRole("textbox", { name: "Search" });
}

async function searchFor(text: string, rows: ResultRowDto[]) {
  commands.search.mockResolvedValue(response(rows));
  const input = screen.getByRole("textbox", { name: "Search" });
  fireEvent.change(input, { target: { value: text } });
  fireEvent.keyDown(input, { key: "Enter" });
  await screen.findByRole("grid", { name: "Search results" });
}

/** The sidebar entry, which carries the count. */
const shortlistNav = () => screen.getByRole("button", { name: /^Shortlist \(\d+\)$/ });

beforeEach(() => {
  vi.clearAllMocks();
  bindings.listeners.clear();
  saved = [];
  commands.shortlistList.mockImplementation(async () => saved.slice());
  commands.star.mockImplementation(async (group: number) => {
    const r = library.find((x) => x.group_id === group);
    if (r) saved = [entryOf(r), ...saved.filter((e) => e.group_id !== group)];
    return null;
  });
  commands.unstar.mockImplementation(async (group: number) => {
    saved = saved.filter((e) => e.group_id !== group);
    return null;
  });
  useAppStore.setState(appInitial, true);
  useSearchStore.setState(searchInitial, true);
  usePlayerStore.setState(playerInitial, true);
});
afterEach(() => cleanup());

describe("shortlist view", () => {
  it("a star from the results shows in the shortlist, and unstar removes it", async () => {
    await boot();
    await searchFor("rain", [rain, wind]);
    expect(shortlistNav().textContent).toBe("Shortlist (0)");

    fireEvent.click(screen.getByRole("button", { name: "Add Rain on Tombstones to shortlist" }));
    fireEvent.click(screen.getByRole("button", { name: "Add Wind Through Ruins to shortlist" }));
    await waitFor(() => expect(shortlistNav().textContent).toBe("Shortlist (2)"));

    fireEvent.click(shortlistNav());
    const list = await screen.findByRole("grid", { name: "Shortlist" });
    // Newest first: Wind was starred last.
    expect(Array.from(list.querySelectorAll("[data-group]")).map((g) => g.getAttribute("data-group"))).toEqual(["4", "1"]);
    // The results row component, without the match pill or "More like this".
    expect(within(list).queryByText("60%")).toBeNull();
    expect(within(list).queryByRole("button", { name: "More like Wind Through Ruins" })).toBeNull();

    fireEvent.click(within(list).getByRole("button", { name: "Remove Wind Through Ruins from shortlist" }));
    expect(commands.unstar).toHaveBeenCalledWith(4);
    await waitFor(() => expect(within(list).queryByRole("row", { name: "Wind Through Ruins" })).toBeNull());
    expect(shortlistNav().textContent).toBe("Shortlist (1)");

    // Back in the results the same row is no longer starred.
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(screen.getByRole("button", { name: "Add Wind Through Ruins to shortlist" }).getAttribute("aria-pressed")).toBe("false");
  });

  it("plays, reveals and greys offline rows", async () => {
    saved = [entryOf(rain), entryOf(crow)];
    await boot();
    fireEvent.click(shortlistNav());
    const list = await screen.findByRole("grid", { name: "Shortlist" });

    expect(within(list).getByRole("row", { name: "Crow Calls Distant" }).getAttribute("data-offline")).toBe("true");
    expect(within(list).getByRole("button", { name: "Reveal Crow Calls Distant in Explorer" }).hasAttribute("disabled")).toBe(true);
    expect(within(within(list).getByRole("row", { name: "Crow Calls Distant" })).getByText("SFX Archive")).toBeTruthy();

    fireEvent.click(within(list).getByRole("button", { name: "Play Rain on Tombstones" }));
    expect(useSearchStore.getState().intent).toMatchObject({ action: "play", audioId: 10, groupId: 1, searchId: null });
    await waitFor(() => expect(usePlayerStore.getState().track?.groupId).toBe(1));

    fireEvent.click(within(list).getByRole("button", { name: "Reveal Rain on Tombstones in Explorer" }));
    expect(useSearchStore.getState().intent).toMatchObject({ action: "reveal", audioId: 10, groupId: 1 });
  });
});
