import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

vi.mock("./bindings", async () => {
  const { bindings } = await import("./test-bindings");
  return { commands: bindings.commands, events: bindings.events };
});

import type { PreparePackProgress, ResultRowDto, WindowScoreDto } from "./bindings";
import { bindings, emit } from "./test-bindings";
import { connectPlayer, playerAudio, usePlayerStore } from "./player-store";
import { PlayerBar } from "./player/PlayerBar";
import { ResultsTable } from "./search/ResultsTable";
import { useSearchStore } from "./search-store";
import { useToastStore } from "./toast";

const { commands } = bindings;
const searchInitial = useSearchStore.getState();
const playerInitial = usePlayerStore.getState();
const audio = playerAudio();

function row(over: Partial<ResultRowDto> & { group_id: number }): ResultRowDto {
  return {
    rank: over.group_id,
    group_type: "single",
    name: `Track ${over.group_id}`,
    pack: "Gothic Horror Vol. 1",
    kind: "music",
    audio_id: over.group_id * 10,
    label: "Main",
    duration_sec: 200,
    cosine: 0.394,
    match_percent: 85,
    best_start_sec: 100,
    online: true,
    starred: false,
    members: [],
    ...over,
  };
}

const song = row({
  group_id: 1,
  group_type: "song",
  name: "Rain on Tombstones",
  members: [
    { audio_id: 10, label: "Main", duration_sec: 200, embedded: true, online: true, is_best: true, role: "main" },
    { audio_id: 11, label: "Intensity 1", duration_sec: 200, embedded: false, online: true, is_best: false, role: "version" },
    { audio_id: 12, label: "Cut 30", duration_sec: 30, embedded: false, online: true, is_best: false, role: "loop_of_main" },
  ],
});
const second = row({ group_id: 2, name: "Hollow Chapel" });
const offline = row({ group_id: 3, name: "Crow Calls Distant", online: false });
const fourth = row({ group_id: 4, name: "Wind Through Ruins" });
const ROWS = [song, second, offline, fourth];

/** Twenty 10 s windows over 200 s; window 10 (100-110 s) is the best. */
function windows(): WindowScoreDto[] {
  return Array.from({ length: 20 }, (_, i) => ({ start_sec: i * 10, len_sec: 10, s: i === 10 ? 1 : 0.2 + (i % 5) * 0.1, cosine: 0.3 }));
}

/** What `window_scores` answers: the windows, whether they are the Main's, and the best start. */
function strip(borrowed = false, best: number | null = 100) {
  return { windows: windows(), borrowed_from_main: borrowed, best_start_sec: best };
}

/** Plays the way the `<audio>` would once the file is loaded: metadata in, then playing. */
async function loaded(duration = 200) {
  await waitFor(() => expect(audio.src).not.toBe(""));
  Object.defineProperty(audio, "duration", { configurable: true, value: duration });
  act(() => {
    audio.dispatchEvent(new Event("loadedmetadata"));
  });
  setPaused(false);
}

function setPaused(paused: boolean) {
  Object.defineProperty(audio, "paused", { configurable: true, value: paused });
  act(() => {
    audio.dispatchEvent(new Event(paused ? "pause" : "play"));
  });
}

function setTime(sec: number) {
  audio.currentTime = sec;
  act(() => {
    audio.dispatchEvent(new Event("timeupdate"));
  });
}

function key(k: string, target: Element | Document = document.body) {
  fireEvent.keyDown(target, { key: k });
}

let disconnect: () => void;

beforeEach(() => {
  vi.clearAllMocks();
  window.localStorage.clear();
  bindings.listeners.clear();
  useSearchStore.setState(searchInitial, true);
  usePlayerStore.setState(playerInitial, true);
  useToastStore.setState({ toast: null });
  useSearchStore.setState({ response: { search_id: 7, rows: ROWS, scale: { min: 0.1, max: 0.4 } }, activeIndex: 0 });
  commands.windowScores.mockImplementation(() => Promise.resolve(strip()));
  audio.removeAttribute("src");
  audio.currentTime = 0;
  Object.defineProperty(audio, "paused", { configurable: true, value: true });
  disconnect = connectPlayer();
});
afterEach(() => {
  disconnect();
  cleanup();
});

function playRow(r: ResultRowDto, audioId = r.audio_id, startSec: number | null = r.best_start_sec) {
  act(() => useSearchStore.getState().play(r, audioId, startSec));
}

describe("playing", () => {
  it("prepares the audio, plays it from the best window and shows the track", async () => {
    commands.prepareAudio.mockResolvedValueOnce({ audio_id: 20, path: "C:\\Lib\\Hollow Chapel.wav", source: "loose" });
    render(<PlayerBar />);
    expect(screen.getByText(/Nothing playing/)).toBeTruthy();
    playRow(second);
    expect(commands.prepareAudio).toHaveBeenCalledWith(expect.stringMatching(/^play-/), 20);
    expect(commands.windowScores).toHaveBeenCalledWith(7, 20, 20);
    await loaded();
    expect(audio.src).toBe("http://asset.localhost/C%3A%5CLib%5CHollow%20Chapel.wav");
    expect(audio.currentTime).toBe(100);
    expect(window.HTMLMediaElement.prototype.play).toHaveBeenCalled();
    expect(screen.getByTitle("Hollow Chapel")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Pause" })).toBeTruthy();
    expect(screen.getByText("3:20")).toBeTruthy(); // total time
    expect(useSearchStore.getState().playing).toEqual({ audioId: 20, groupId: 2 });
  });

  it("plays a version from its start, and resumes the same track instead of reloading it", async () => {
    render(<PlayerBar />);
    playRow(song, 11, null);
    expect(commands.prepareAudio).toHaveBeenCalledWith(expect.any(String), 11);
    await loaded();
    expect(audio.currentTime).toBe(0);
    expect(screen.getByTitle("Rain on Tombstones Intensity 1")).toBeTruthy();

    setPaused(true);
    expect(useSearchStore.getState().playing).toBeNull();
    commands.prepareAudio.mockClear();
    playRow(song, 11, null);
    expect(commands.prepareAudio).not.toHaveBeenCalled();
    expect(window.HTMLMediaElement.prototype.play).toHaveBeenCalledTimes(2);
  });

  it("toggles with the play button and keeps the row's state in step with the audio", async () => {
    render(<PlayerBar />);
    expect((screen.getByRole("button", { name: "Play" }) as HTMLButtonElement).disabled).toBe(true);
    playRow(second);
    await loaded();
    Object.defineProperty(audio, "paused", { configurable: true, value: false });
    fireEvent.click(screen.getByRole("button", { name: "Pause" }));
    expect(window.HTMLMediaElement.prototype.pause).toHaveBeenCalled();
    setPaused(true);
    expect(screen.getByRole("button", { name: "Play" })).toBeTruthy();
    expect(useSearchStore.getState().playing).toBeNull();
  });

  it("shows the real reason when a file cannot be prepared, and the drive when it is offline", async () => {
    render(<PlayerBar />);
    commands.prepareAudio.mockRejectedValueOnce({ kind: "file_missing", path: "E:\\Music\\a.wav" });
    playRow(second);
    await waitFor(() => expect(useToastStore.getState().toast?.text).toContain("E:\\Music\\a.wav is not there any more"));
    expect(useToastStore.getState().toast?.tone).toBe("error");
    expect(useSearchStore.getState().playing).toBeNull();
    expect(screen.getByText(/Nothing playing/)).toBeTruthy();

    commands.prepareAudio.mockRejectedValueOnce({ kind: "offline", volume_label: "SFX Archive" });
    playRow(fourth);
    await waitFor(() => expect(useToastStore.getState().toast?.text).toBe("Connect SFX Archive to play"));
    expect(useToastStore.getState().toast?.tone).toBe("offline");
  });

  it("toasts a file the player cannot decode", async () => {
    render(<PlayerBar />);
    playRow(second);
    await loaded();
    act(() => {
      audio.dispatchEvent(new Event("error"));
    });
    expect(useToastStore.getState().toast?.text).toContain("cannot be played");
    expect(useSearchStore.getState().playing).toBeNull();
  });
});

describe("Preparing pack", () => {
  it("shows progress for the first play from a nested pack, then plays", async () => {
    let finish: (v: unknown) => void = () => undefined;
    commands.prepareAudio.mockImplementationOnce(() => new Promise((resolve) => (finish = resolve)));
    render(<PlayerBar />);
    playRow(second);
    expect(screen.getByText("Loading…")).toBeTruthy();
    const progress = (p: Partial<PreparePackProgress>) =>
      act(() => emit("prepare-pack-progress", { request_id: "x", audio_id: 20, stage: "preparing_pack", done: 0, total: 100, ...p }));
    progress({ done: 46, total: 100 });
    expect(screen.getByText("Preparing pack…")).toBeTruthy();
    expect(screen.getByText("46%")).toBeTruthy();
    expect(screen.getByRole("progressbar", { name: "Preparing pack" }).getAttribute("aria-valuenow")).toBe("46");
    expect((screen.getByRole("button", { name: /Jump to best window/ }) as HTMLButtonElement).disabled).toBe(true);
    // Progress for another track is not ours.
    progress({ audio_id: 99, done: 90 });
    expect(screen.getByText("46%")).toBeTruthy();

    finish({ audio_id: 20, path: "C:\\cache\\a.wav", source: "extract_cache" });
    await loaded();
    expect(screen.queryByText("Preparing pack…")).toBeNull();
    expect(screen.getByRole("button", { name: "Pause" })).toBeTruthy();
  });

  it("Cancel stops waiting; the late result is ignored", async () => {
    let finish: (v: unknown) => void = () => undefined;
    commands.prepareAudio.mockImplementationOnce(() => new Promise((resolve) => (finish = resolve)));
    render(<PlayerBar />);
    playRow(second);
    act(() => emit("prepare-pack-progress", { request_id: "x", audio_id: 20, stage: "preparing_pack", done: 10, total: 100 }));
    const request = commands.prepareAudio.mock.calls.at(-1)?.[0];
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(commands.cancelPrepare).toHaveBeenCalledWith(request);
    expect(screen.getByText(/Nothing playing/)).toBeTruthy();
    expect(useSearchStore.getState().playing).toBeNull();
    finish({ audio_id: 20, path: "C:\\cache\\a.wav", source: "extract_cache" });
    await Promise.resolve();
    expect(audio.getAttribute("src")).toBeNull();
  });

  it("a second click on the preparing row cancels it", async () => {
    commands.prepareAudio.mockImplementationOnce(() => new Promise(() => undefined));
    render(<PlayerBar />);
    playRow(second);
    playRow(second); // the row toggles: pause intent
    expect(screen.getByText(/Nothing playing/)).toBeTruthy();
    expect(commands.cancelPrepare).toHaveBeenCalledTimes(1);
  });
});

describe("splice strip", () => {
  it("positions each window by start and length over the duration and marks the best", async () => {
    render(<PlayerBar />);
    playRow(second);
    await loaded();
    await waitFor(() => expect(document.querySelectorAll("[data-window]")).toHaveLength(20));
    const w10 = document.querySelector<HTMLElement>('[data-window="100"]');
    expect(w10?.style.left).toBe("50%");
    expect(w10?.style.height).toBe("22px"); // 5 + 17 * 1
    expect(document.querySelector<HTMLElement>('[data-window="0"]')?.style.height).toBe("8.4px");
    expect(document.querySelector<HTMLElement>("[data-best-tick]")?.style.left).toBe("50%");
    expect(document.querySelector("[data-best-bar]")).not.toBeNull();
    setTime(60);
    expect(document.querySelector<HTMLElement>("[data-playhead]")?.style.left).toBe("30%");
    expect(document.querySelector('[data-window="50"]')?.hasAttribute("data-played")).toBe(true);
    expect(document.querySelector('[data-window="70"]')?.hasAttribute("data-played")).toBe(false);
  });

  it("a short clip is one window filling the strip", async () => {
    commands.windowScores.mockResolvedValue({ windows: [{ start_sec: 0, len_sec: 4, s: 1, cosine: 0.4 }], borrowed_from_main: false, best_start_sec: 0 });
    const clip = row({ group_id: 5, duration_sec: 4, best_start_sec: 0 });
    useSearchStore.setState({ response: { search_id: 7, rows: [clip], scale: null } });
    render(<PlayerBar />);
    playRow(clip);
    await loaded(4);
    await waitFor(() => expect(document.querySelectorAll("[data-window]")).toHaveLength(1));
    expect(document.querySelector<HTMLElement>("[data-window]")?.style.width).toContain("100%");
  });

  it("asks the backend for the strip of a version with the row's own audio, and shows what it lends", async () => {
    // The backend decides: the Main's windows for a version of the Main's length, nothing for a much shorter cut.
    commands.windowScores.mockImplementation((_s, id) => Promise.resolve(id === 11 ? strip(true, 100) : null));
    render(<PlayerBar />);
    playRow(song, 11, null);
    await loaded(200);
    await waitFor(() => expect(commands.windowScores).toHaveBeenCalledWith(7, 11, 10));
    await waitFor(() => expect(document.querySelectorAll("[data-window]")).toHaveLength(20));
    expect(screen.getByRole("button", { name: /Jump to best window at 1:40/ })).toBeTruthy();

    playRow(song, 12, null); // Cut 30: the backend sends nothing
    await loaded(30);
    await waitFor(() => expect(commands.windowScores).toHaveBeenCalledWith(7, 12, 10));
    expect(document.querySelectorAll("[data-window]")).toHaveLength(0);
    expect(screen.getByRole("slider", { name: "Seek" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Jump to best window" })).toBeTruthy();
  });

  it("marks the best window by tolerance, not float equality", async () => {
    commands.windowScores.mockResolvedValue(strip(false, 100.0000001));
    render(<PlayerBar />);
    playRow(second, 20, null);
    await loaded();
    await waitFor(() => expect(document.querySelector("[data-best-tick]")).not.toBeNull());
    expect(document.querySelector<HTMLElement>("[data-best-tick]")?.style.left).toBe("50%");
  });

  it("falls back to a plain scrubber when there are no scores", async () => {
    commands.windowScores.mockResolvedValue(null);
    render(<PlayerBar />);
    playRow(second);
    await loaded();
    expect(document.querySelectorAll("[data-window]")).toHaveLength(0);
    expect(screen.getByRole("slider", { name: "Seek" }).getAttribute("aria-valuemax")).toBe("200");
  });

  it("skips window scores for audio that was not played from a search", async () => {
    useSearchStore.setState({ response: null });
    render(<PlayerBar />);
    act(() => usePlayerStore.getState().play({ ...(usePlayerStoreTrack()), searchId: null }, null));
    await loaded();
    expect(commands.windowScores).not.toHaveBeenCalled();
  });
});

function usePlayerStoreTrack() {
  return {
    audioId: 50,
    groupId: 5,
    searchId: null,
    rowAudioId: 50,
    title: "Shortlisted",
    name: "Shortlisted",
    pack: "Pack",
    kind: "music" as const,
    rowDurationSec: 200,
    bestStartSec: null,
    starred: true,
    source: "results" as const,
  };
}

describe("seeking and best window", () => {
  it("seeks from the strip, jumps to the best window and back to the start", async () => {
    render(<PlayerBar />);
    playRow(second, 20, 0);
    await loaded();
    const strip = screen.getByRole("slider", { name: "Seek" });
    strip.getBoundingClientRect = () => ({ left: 100, width: 400, top: 0, right: 500, bottom: 34, height: 34, x: 100, y: 0, toJSON: () => ({}) });
    fireEvent.pointerDown(strip, { clientX: 300, button: 0, pointerId: 1 });
    expect(audio.currentTime).toBe(100);

    setTime(150);
    fireEvent.click(screen.getByRole("button", { name: /Jump to best window at 1:40/ }));
    expect(audio.currentTime).toBe(100);
    fireEvent.click(screen.getByRole("button", { name: "From start" }));
    expect(audio.currentTime).toBe(0);
    setTime(75);
    expect(screen.getByText("1:15")).toBeTruthy();
  });

  it("keys: Space, Left / Right, N / P; ignored while typing or on a focused button", async () => {
    render(
      <>
        <input aria-label="field" />
        <PlayerBar />
      </>,
    );
    playRow(second, 20, 0);
    await loaded();
    setTime(50);
    key("ArrowRight");
    expect(audio.currentTime).toBe(55);
    key("ArrowLeft");
    key("ArrowLeft");
    expect(audio.currentTime).toBe(45);
    Object.defineProperty(audio, "paused", { configurable: true, value: false });
    key(" ");
    expect(window.HTMLMediaElement.prototype.pause).toHaveBeenCalled();

    const typed = screen.getByLabelText("field");
    key("ArrowRight", typed);
    key(" ", typed);
    key("n", typed);
    expect(audio.currentTime).toBe(45);
    expect(commands.prepareAudio).toHaveBeenCalledTimes(1);

    // Space on a focused button is the button's own press, not a global toggle.
    (window.HTMLMediaElement.prototype.pause as ReturnType<typeof vi.fn>).mockClear();
    key(" ", screen.getByRole("button", { name: "From start" }));
    expect(window.HTMLMediaElement.prototype.pause).not.toHaveBeenCalled();
  });
});

describe("previous / next result", () => {
  it("steps through the current results, skipping offline rows, with buttons and N / P", async () => {
    render(<PlayerBar />);
    playRow(second);
    await loaded();
    fireEvent.click(screen.getByRole("button", { name: "Next result" }));
    // Row 3 is offline: next is row 4.
    expect(commands.prepareAudio).toHaveBeenLastCalledWith(expect.any(String), 40);
    expect(useSearchStore.getState().activeIndex).toBe(3);
    await loaded();
    expect(screen.getByTitle("Wind Through Ruins")).toBeTruthy();

    key("p");
    expect(commands.prepareAudio).toHaveBeenLastCalledWith(expect.any(String), 20);
    await loaded();
    key("p");
    expect(commands.prepareAudio).toHaveBeenLastCalledWith(expect.any(String), 10);
    await loaded();
    key("p");
    expect(useToastStore.getState().toast?.text).toBe("That was the first result.");
    expect(commands.prepareAudio).toHaveBeenCalledTimes(4);
  });

  it("is disabled with no results", () => {
    useSearchStore.setState({ response: null });
    render(<PlayerBar />);
    expect((screen.getByRole("button", { name: "Next result" }) as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("volume", () => {
  it("applies and persists the volume, and restores it", () => {
    render(<PlayerBar />);
    fireEvent.change(screen.getByRole("slider", { name: "Volume" }), { target: { value: "35" } });
    expect(audio.volume).toBeCloseTo(0.35);
    expect(window.localStorage.getItem("vibecheck.volume")).toBe("0.35");
    fireEvent.click(screen.getByRole("button", { name: "Mute" }));
    expect(audio.muted).toBe(true);
    expect(screen.getByRole("button", { name: "Unmute" })).toBeTruthy();
  });
});

describe("star, reveal, extract", () => {
  it("stars the playing group through the results (optimistic, rolled back on failure)", async () => {
    render(<PlayerBar />);
    playRow(second);
    await loaded();
    fireEvent.click(screen.getByRole("button", { name: "Add Hollow Chapel to shortlist" }));
    expect(commands.star).toHaveBeenCalledWith(2);
    expect(screen.getByRole("button", { name: "Remove Hollow Chapel from shortlist" }).getAttribute("aria-pressed")).toBe("true");
    expect(useSearchStore.getState().response?.rows[1]?.starred).toBe(true);
    commands.unstar.mockRejectedValueOnce({ kind: "other", message: "disk full" });
    fireEvent.click(screen.getByRole("button", { name: "Remove Hollow Chapel from shortlist" }));
    await waitFor(() => expect(useToastStore.getState().toast?.text).toBe("disk full"));
    expect(screen.getByRole("button", { name: "Remove Hollow Chapel from shortlist" })).toBeTruthy();
  });

  it("stars a track that is not in the current results directly", async () => {
    useSearchStore.setState({ response: null });
    render(<PlayerBar />);
    act(() => usePlayerStore.getState().play({ ...usePlayerStoreTrack(), starred: false }, null));
    await loaded();
    fireEvent.click(screen.getByRole("button", { name: "Add Shortlisted to shortlist" }));
    expect(commands.star).toHaveBeenCalledWith(5);
  });

  it("reveals the playing track and the track of a reveal intent; failures are toasted", async () => {
    render(<PlayerBar />);
    playRow(second);
    await loaded();
    fireEvent.click(screen.getByRole("button", { name: "Reveal in Explorer" }));
    expect(commands.revealAudio).toHaveBeenCalledWith(expect.stringMatching(/^reveal-/), 20);
    act(() => useSearchStore.getState().reveal(song, 11));
    expect(commands.revealAudio).toHaveBeenLastCalledWith(expect.any(String), 11);
    commands.revealAudio.mockRejectedValueOnce({ kind: "file_missing", path: "E:\\x.zip" });
    fireEvent.click(screen.getByRole("button", { name: "Reveal in Explorer" }));
    await waitFor(() => expect(useToastStore.getState().toast?.text).toContain("E:\\x.zip"));
  });

  it("mentions Preparing pack once when revealing from a pack that is not ready yet", async () => {
    commands.revealAudio.mockImplementationOnce(() => new Promise(() => undefined));
    render(<PlayerBar />);
    act(() => useSearchStore.getState().reveal(song, 11));
    const id = commands.revealAudio.mock.calls[0]?.[0] as string;
    const progress = () => act(() => emit("prepare-pack-progress", { request_id: id, audio_id: 11, stage: "preparing_pack", done: 5, total: 100 }));
    progress();
    expect(useToastStore.getState().toast?.text).toContain("Preparing pack");
    useToastStore.setState({ toast: null });
    progress();
    expect(useToastStore.getState().toast).toBeNull();
  });

  it("Extract to… asks for a folder, copies there and says where; cancelling does nothing", async () => {
    render(<PlayerBar />);
    playRow(second);
    await loaded();
    commands.pickFolder.mockResolvedValueOnce(null);
    fireEvent.click(screen.getByRole("button", { name: "Extract to…" }));
    await waitFor(() => expect(commands.pickFolder).toHaveBeenCalledWith("Extract to…"));
    expect(commands.extractAudioTo).not.toHaveBeenCalled();

    commands.pickFolder.mockResolvedValueOnce("D:\\Sounds");
    commands.extractAudioTo.mockResolvedValueOnce("D:\\Sounds\\Hollow Chapel.wav");
    fireEvent.click(screen.getByRole("button", { name: "Extract to…" }));
    await waitFor(() => expect(commands.extractAudioTo).toHaveBeenCalledWith(expect.stringMatching(/^extract-/), 20, "D:\\Sounds"));
    await waitFor(() => expect(useToastStore.getState().toast?.text).toBe("Saved a copy to D:\\Sounds\\Hollow Chapel.wav"));
  });

  it("explains a refused destination", async () => {
    render(<PlayerBar />);
    playRow(second);
    await loaded();
    commands.pickFolder.mockResolvedValueOnce("E:\\Music\\copies");
    commands.extractAudioTo.mockRejectedValueOnce({ kind: "destination_in_library", path: "E:\\Music\\copies" });
    fireEvent.click(screen.getByRole("button", { name: "Extract to…" }));
    await waitFor(() => expect(useToastStore.getState().toast?.text).toContain("is inside a library folder"));
    expect(useToastStore.getState().toast?.tone).toBe("error");
  });
});

describe("drag-out", () => {
  const grip = () => screen.getAllByRole("button", { name: /^Drag / })[0] as HTMLElement;

  it("prepares on pointer-down and starts the native drag once the pointer moves, never taking a path from the UI", async () => {
    render(<PlayerBar />);
    playRow(second);
    await loaded();
    fireEvent.pointerDown(grip(), { clientX: 10, clientY: 10, button: 0 });
    expect(commands.dragOutPrepare).toHaveBeenCalledWith(expect.stringMatching(/^drag-/), 20);
    await Promise.resolve();
    fireEvent.pointerMove(window, { clientX: 11, clientY: 11 });
    expect(commands.startDragOut).not.toHaveBeenCalled(); // below the threshold
    fireEvent.pointerMove(window, { clientX: 30, clientY: 10 });
    expect(commands.startDragOut).toHaveBeenCalledWith(20);
    fireEvent.pointerMove(window, { clientX: 60, clientY: 10 });
    expect(commands.startDragOut).toHaveBeenCalledTimes(1);
  });

  it("waits for a slow preparation, and does nothing if the button was released first", async () => {
    let ready: (v: unknown) => void = () => undefined;
    commands.dragOutPrepare.mockImplementationOnce(() => new Promise((resolve) => (ready = resolve)));
    render(<PlayerBar />);
    playRow(second);
    await loaded();
    fireEvent.pointerDown(grip(), { clientX: 0, clientY: 0, button: 0 });
    fireEvent.pointerMove(window, { clientX: 40, clientY: 0 });
    expect(commands.startDragOut).not.toHaveBeenCalled();
    ready(null);
    await waitFor(() => expect(commands.startDragOut).toHaveBeenCalledWith(20));

    commands.startDragOut.mockClear();
    commands.dragOutPrepare.mockImplementationOnce(() => new Promise((resolve) => (ready = resolve)));
    fireEvent.pointerDown(grip(), { clientX: 0, clientY: 0, button: 0 });
    fireEvent.pointerMove(window, { clientX: 40, clientY: 0 });
    fireEvent.pointerUp(window);
    ready(null);
    await Promise.resolve();
    await Promise.resolve();
    expect(commands.startDragOut).not.toHaveBeenCalled();
  });

  it("a plain click on the handle drags nothing, and a failed preparation says why", async () => {
    render(<PlayerBar />);
    playRow(second);
    await loaded();
    fireEvent.pointerDown(grip(), { clientX: 0, clientY: 0, button: 0 });
    fireEvent.pointerUp(window);
    fireEvent.pointerMove(window, { clientX: 50, clientY: 0 });
    await Promise.resolve();
    expect(commands.startDragOut).not.toHaveBeenCalled();

    commands.dragOutPrepare.mockRejectedValueOnce({ kind: "offline", volume_label: "Archive" });
    fireEvent.pointerDown(grip(), { clientX: 0, clientY: 0, button: 0 });
    await waitFor(() => expect(useToastStore.getState().toast?.text).toBe("Connect Archive to play"));
  });

  it("every row has a handle: main rows (on hover actions), versions and the player", async () => {
    useSearchStore.setState({ expanded: [1] });
    render(
      <>
        <ResultsTable off={null} />
        <PlayerBar />
      </>,
    );
    const mainRow = screen.getByRole("row", { name: "Hollow Chapel" });
    fireEvent.pointerDown(within(mainRow).getByRole("button", { name: "Drag Hollow Chapel" }), { clientX: 0, clientY: 0, button: 0 });
    expect(commands.dragOutPrepare).toHaveBeenLastCalledWith(expect.any(String), 20);
    fireEvent.pointerUp(window);
    const version = screen.getByRole("row", { name: "Rain on Tombstones Intensity 1" });
    fireEvent.pointerDown(within(version).getByRole("button", { name: /^Drag/ }), { clientX: 0, clientY: 0, button: 0 });
    expect(commands.dragOutPrepare).toHaveBeenLastCalledWith(expect.any(String), 11);
    fireEvent.pointerUp(window);
    // The offline row's handle is disabled.
    const off = screen.getByRole("row", { name: "Crow Calls Distant" });
    fireEvent.pointerDown(within(off).getByRole("button", { name: /^Drag/ }), { clientX: 0, clientY: 0, button: 0 });
    expect(commands.dragOutPrepare).toHaveBeenCalledTimes(2);
  });
});
