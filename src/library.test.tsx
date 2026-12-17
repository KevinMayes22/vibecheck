import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

vi.mock("./bindings", async () => {
  const { bindings } = await import("./test-bindings");
  return { commands: bindings.commands, events: bindings.events };
});

import { App } from "./App";
import type { RootDto, ScanProgressDto, ScanQueueDto } from "./bindings";
import { useLibraryStore } from "./library-store";
import { useSearchStore } from "./search-store";
import { useAppStore } from "./store";
import { bindings, emit } from "./test-bindings";
import { device, engine, model, overview } from "./test-fixtures";
import { useToastStore } from "./toast";

const { commands } = bindings;
const appInitial = useAppStore.getState();
const searchInitial = useSearchStore.getState();
const libraryInitial = useLibraryStore.getState();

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
    track_count: 4812,
    error_count: 0,
    ...over,
  };
}

const ovani = root({ id: 1, name: "Ovani Music" });
const sfx = root({ id: 2, name: "SFX Archive", state: "offline", current_path: null, volume_label: "SFX Archive (F:)", track_count: 3902 });
const music = root({ id: 3, name: "Music", volume_label: "Local Disk (D:)", display_path: "D:\\Audio\\Music", current_path: "D:\\Audio\\Music", track_count: 0 });

const idle: ScanQueueDto = { running: null, pending: [], awaiting_confirmation: [], progress: null };

function progress(over: Partial<ScanProgressDto> = {}): ScanProgressDto {
  return {
    root_id: 1,
    phase: "scanning",
    files_found: 1000,
    files_done: 390,
    skipped: 120,
    duplicates: 4,
    embedded: 266,
    errors: 3,
    zips_found: 10,
    zips_done: 3,
    current: "Gothic Horror Vol. 2.zip > Hollow Chapel Main.wav",
    device: "DirectML",
    percent: 39,
    ...over,
  };
}

async function boot(roots: RootDto[] = [ovani, sfx, music], queue: ScanQueueDto = idle) {
  commands.modelsOverview.mockResolvedValue(overview(model(["ready", "ready", "ready", "ready"])));
  commands.engineState.mockResolvedValue(engine);
  commands.deviceGet.mockResolvedValue(device);
  commands.rootsList.mockResolvedValue(roots);
  commands.scanQueue.mockResolvedValue(queue);
  render(<App />);
  await waitFor(() => expect(useAppStore.getState().view).not.toBeNull());
  act(() => useAppStore.getState().goto("workspace"));
  await screen.findByRole("region", { name: "Library" });
  await waitFor(() => expect(useLibraryStore.getState().roots.length).toBe(roots.length));
}

beforeEach(() => {
  vi.clearAllMocks();
  bindings.listeners.clear();
  useAppStore.setState(appInitial, true);
  useSearchStore.setState(searchInitial, true);
  useLibraryStore.setState(libraryInitial, true);
  useToastStore.setState({ toast: null });
});
afterEach(() => cleanup());

describe("library sidebar", () => {
  it("lists roots with counts, the offline drive and where each lives", async () => {
    await boot();
    const list = screen.getByRole("list", { name: "Library folders" });
    const rows = within(list).getAllByRole("listitem");
    expect(rows).toHaveLength(3);
    expect(within(rows[0] as HTMLElement).getByText("Ovani Music")).toBeTruthy();
    expect(within(rows[0] as HTMLElement).getByText("4,812")).toBeTruthy();
    expect(within(rows[0] as HTMLElement).getByText(/Expansion Drive \(E:\) · E:\\Ovani Music/)).toBeTruthy();
    const offline = rows[1] as HTMLElement;
    expect(offline.dataset.state).toBe("offline");
    expect(within(offline).getByText("Offline")).toBeTruthy();
    expect(within(offline).getByText("Connect SFX Archive (F:)")).toBeTruthy();
    expect(within(offline).getByRole("button", { name: "Re-scan SFX Archive" }).hasAttribute("disabled")).toBe(true);
  });

  it("re-scans a root and removes it only after confirming", async () => {
    await boot();
    fireEvent.click(screen.getByRole("button", { name: "Re-scan Ovani Music" }));
    expect(commands.scanRoot).toHaveBeenCalledWith(1);

    fireEvent.click(screen.getByRole("button", { name: "Remove Music" }));
    expect(commands.rootRemove).not.toHaveBeenCalled();
    const dialog = await screen.findByRole("dialog", { name: "Remove Music?" });
    expect(dialog.textContent).toContain("Nothing on disk is changed or deleted");
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(commands.rootRemove).toHaveBeenCalledWith(3));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("cancelling the remove question removes nothing", async () => {
    await boot();
    fireEvent.click(screen.getByRole("button", { name: "Remove Music" }));
    fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
    expect(commands.rootRemove).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("adds a folder through the native picker and says when it was merged", async () => {
    await boot([ovani]);
    commands.pickFolder.mockResolvedValue("E:\\Ovani Music\\Extra");
    commands.rootAdd.mockResolvedValue({ kind: "added", root_id: 9, absorbed: [4, 5], path: "E:\\Ovani Music\\Extra", scan_queued: true, scan_error: null });
    fireEvent.click(screen.getByRole("button", { name: "Add Music Folder" }));
    await waitFor(() => expect(commands.rootAdd).toHaveBeenCalledWith("E:\\Ovani Music\\Extra", null));
    expect((await screen.findByRole("status")).textContent).toContain("Merged 2 existing folders into this one");
  });

  it("shows the backend's refusal for a folder inside an existing root", async () => {
    await boot([ovani]);
    commands.pickFolder.mockResolvedValue("E:\\Ovani Music\\Sub");
    commands.rootAdd.mockRejectedValue({ kind: "covered", existing: "E:\\Ovani Music", message: "already covered by E:\\Ovani Music" });
    fireEvent.click(screen.getByRole("button", { name: "Add Music Folder" }));
    expect((await screen.findByRole("alert")).textContent).toContain("already covered by E:\\Ovani Music");
  });

  it("reports an added folder that could not be scanned yet", async () => {
    await boot([]);
    commands.pickFolder.mockResolvedValue("D:\\Music");
    commands.rootAdd.mockResolvedValue({ kind: "added", root_id: 9, absorbed: [], path: "D:\\Music", scan_queued: false, scan_error: "the search model is not installed" });
    fireEvent.click(screen.getByRole("button", { name: "Add Music Folder" }));
    expect((await screen.findByRole("alert")).textContent).toContain("not scanned yet: the search model is not installed");
  });

  it("asks about a look-alike drive while adding, and adds as a new disk on No", async () => {
    await boot([]);
    commands.pickFolder.mockResolvedValue("F:\\Samples");
    const rebind = { volume_id: 4, key: "vol-key", label: "Samples", base_path: "F:\\", serial: null };
    commands.rootAdd.mockResolvedValueOnce({ kind: "rebind_proposed", rebind, path: "F:\\Samples" });
    fireEvent.click(screen.getByRole("button", { name: "Add Music Folder" }));
    const dialog = await screen.findByRole("dialog", { name: "Is this the same disk?" });
    expect(dialog.textContent).toContain("Is Samples at F:\\ the same disk as before?");
    commands.rootAdd.mockResolvedValueOnce({ kind: "added", root_id: 9, absorbed: [], path: "F:\\Samples", scan_queued: true, scan_error: null });
    fireEvent.click(within(dialog).getByRole("button", { name: "No, a different disk" }));
    await waitFor(() => expect(commands.rootAdd).toHaveBeenLastCalledWith("F:\\Samples", "new_volume"));
  });

  it("confirms a look-alike drive that startup found unconfirmed, driven by the roots state", async () => {
    const rebind = { volume_id: 6, key: "k2", label: "Expansion Drive", base_path: "G:\\", serial: null };
    await boot([root({ id: 1, name: "Ovani Music", state: "unconfirmed", rebind })]);
    const dialog = await screen.findByRole("dialog", { name: "Is this the same disk?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Yes, same disk" }));
    await waitFor(() => expect(commands.rebindConfirm).toHaveBeenCalledWith(6, "k2", null));
  });

  it("closes the look-alike question without answering and keeps an Unconfirmed tag", async () => {
    const rebind = { volume_id: 6, key: "k2", label: "Expansion Drive", base_path: "G:\\", serial: null };
    await boot([root({ id: 1, name: "Ovani Music", state: "unconfirmed", rebind })]);
    fireEvent.click(await screen.findByRole("button", { name: "Not now" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(commands.rebindConfirm).not.toHaveBeenCalled();
    const row = screen.getByRole("listitem");
    expect(within(row).getByText("Unconfirmed")).toBeTruthy();
    fireEvent.click(within(row).getByRole("button", { name: /same disk\?/ }));
    expect(await screen.findByRole("dialog", { name: "Is this the same disk?" })).toBeTruthy();
  });
});

describe("scan progress", () => {
  it("shows the live scan from queue and progress events, and cancels it", async () => {
    await boot();
    expect(screen.queryByRole("region", { name: "Scan progress" })).toBeNull();
    act(() => emit("scan-queue", { queue: { running: 1, pending: [3], awaiting_confirmation: [], progress: null } }));
    act(() => emit("scan-progress", { progress: progress() }));
    const panel = await screen.findByRole("region", { name: "Scan progress" });
    expect(within(panel).getByText("Scanning Ovani Music")).toBeTruthy();
    expect(within(panel).getByText("39%")).toBeTruthy();
    expect(within(panel).getByRole("progressbar").getAttribute("aria-valuenow")).toBe("39");
    expect(within(panel).getByText("266")).toBeTruthy(); // indexed
    expect(within(panel).getByText("120")).toBeTruthy(); // skipped
    expect(within(panel).getByText("3")).toBeTruthy(); // errors
    expect(within(panel).getByText("390 / 1,000+")).toBeTruthy();
    expect(within(panel).getByText("Gothic Horror Vol. 2.zip > Hollow Chapel Main.wav")).toBeTruthy();
    expect(within(panel).getByText("Queued next: Music")).toBeTruthy();
    const row = screen.getByRole("list", { name: "Library folders" }).querySelector("[data-root='1']") as HTMLElement;
    expect(within(row).getByText(/Scanning · Expansion Drive \(E:\) · E:\\Ovani Music/)).toBeTruthy();
    expect(within(row).getByRole("progressbar").getAttribute("aria-valuenow")).toBe("39");
    expect(within(row).getByText("390 / 1,000")).toBeTruthy();
    expect(within(screen.getByRole("list", { name: "Library folders" }).querySelector("[data-root='3']") as HTMLElement).getByText("queued")).toBeTruthy();

    fireEvent.click(within(panel).getByRole("button", { name: "Stop after current file" }));
    expect(commands.scanCancel).toHaveBeenCalledWith(1);
  });

  it("is indeterminate while the folder is still being listed, and goes away when the queue empties", async () => {
    await boot();
    act(() => emit("scan-queue", { queue: { running: 1, pending: [], awaiting_confirmation: [], progress: null } }));
    act(() => emit("scan-progress", { progress: progress({ phase: "walking", percent: null, files_found: 0, files_done: 0 }) }));
    const panel = await screen.findByRole("region", { name: "Scan progress" });
    expect(within(panel).getByText("Listing folders…")).toBeTruthy();
    expect(within(panel).queryByRole("progressbar")).toBeNull();
    act(() => emit("scan-queue", { queue: idle }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Scan progress" })).toBeNull());
  });

  it("refreshes the roots when a scan finishes and shows a failure inline", async () => {
    await boot();
    commands.rootsList.mockResolvedValue([{ ...ovani, track_count: 5000 }, sfx, music]);
    act(() => emit("scan-finished", { result: { root_id: 1, outcome: { kind: "failed", error: "database error" }, progress: progress(), elapsed_ms: 10 } }));
    act(() => emit("library-changed", { reason: "scan" }));
    expect(await screen.findByText("5,000")).toBeTruthy();
    expect((await screen.findByRole("alert")).textContent).toContain("Scan failed: database error");
  });

  it("tells the user a scan needs the model instead of failing silently", async () => {
    await boot();
    commands.scanRoot.mockRejectedValueOnce({ kind: "no_model" });
    fireEvent.click(screen.getByRole("button", { name: "Re-scan Ovani Music" }));
    expect((await screen.findByRole("alert")).textContent).toContain("Scanning needs the search model");
  });
});

describe("missing folders", () => {
  const awaiting: ScanQueueDto = { ...idle, awaiting_confirmation: [{ root_id: 1, path: "E:\\Ovani Music" }] };

  it("asks to remove or keep a root whose folder vanished, and removes through the backend only on Remove", async () => {
    await boot([ovani], awaiting);
    const dialog = await screen.findByRole("dialog", { name: "Folder is missing" });
    expect(dialog.textContent).toContain("E:\\Ovani Music");
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove from library" }));
    await waitFor(() => expect(commands.rootConfirmMissing).toHaveBeenCalledWith(1));
    expect(commands.rootRemove).not.toHaveBeenCalled();
  });

  it("keeps the root on Keep it and does not ask again this session", async () => {
    await boot([ovani], awaiting);
    fireEvent.click(await screen.findByRole("button", { name: "Keep it" }));
    await waitFor(() => expect(commands.rootKeepMissing).toHaveBeenCalledWith(1));
    expect(commands.rootConfirmMissing).not.toHaveBeenCalled();
    act(() => emit("scan-queue", { queue: awaiting }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("scan errors", () => {
  it("counts errors, lists them per root and reloads on the root picker", async () => {
    commands.scanErrorsList.mockImplementation((id: number) =>
      Promise.resolve(
        id === 1
          ? [
              { id: 1, root_id: 1, location: "Pack.zip > Bonus.zip > Stems.zip", error: "Zip nested more than one level deep", at: 1_700_000_000 },
              { id: 2, root_id: 1, location: "Tavern Night Cut 30.mp3", error: "Invalid MP3 frame", at: 1_700_000_001 },
            ]
          : [],
      ),
    );
    await boot([root({ id: 1, name: "Ovani Music", error_count: 2 }), sfx, music]);
    const entry = await screen.findByRole("button", { name: /Scan errors/ });
    expect(entry.textContent).toContain("2");
    fireEvent.click(entry);
    const drawer = await screen.findByRole("complementary", { name: "Scan errors" });
    expect(await within(drawer).findByText("Zip nested more than one level deep")).toBeTruthy();
    expect(within(drawer).getByText("Pack.zip > Bonus.zip > Stems.zip")).toBeTruthy();
    expect(within(drawer).getByText("2 files")).toBeTruthy();

    fireEvent.change(within(drawer).getByRole("combobox", { name: "Root" }), { target: { value: "3" } });
    expect(await within(drawer).findByText("No scan errors for this folder.")).toBeTruthy();
    fireEvent.click(within(drawer).getByRole("button", { name: "Re-scan Music" }));
    expect(commands.scanRoot).toHaveBeenCalledWith(3);
    fireEvent.click(within(drawer).getByRole("button", { name: "Close scan errors" }));
    expect(screen.queryByRole("complementary", { name: "Scan errors" })).toBeNull();
  });
});

describe("setup: add the first folder", () => {
  async function bootReady() {
    commands.modelsOverview.mockResolvedValue(overview(model(["ready", "ready", "ready", "ready"])));
    commands.engineState.mockResolvedValue(engine);
    commands.deviceGet.mockResolvedValue(device);
    commands.rootsList.mockResolvedValue([]);
    render(<App />);
    await waitFor(() => expect(useAppStore.getState().view).not.toBeNull());
    act(() => useAppStore.getState().goto("setup"));
  }

  it("picks a folder, adds it and opens the workspace", async () => {
    await bootReady();
    commands.pickFolder.mockResolvedValue("D:\\Music");
    commands.rootAdd.mockResolvedValue({ kind: "added", root_id: 1, absorbed: [], path: "D:\\Music", scan_queued: true, scan_error: null });
    fireEvent.click(await screen.findByRole("button", { name: /Add music folder/ }));
    await waitFor(() => expect(useAppStore.getState().view).toBe("workspace"));
    expect(commands.rootAdd).toHaveBeenCalledWith("D:\\Music", null);
  });

  it("stays on Setup when the picker is cancelled, and can be skipped", async () => {
    await bootReady();
    commands.pickFolder.mockResolvedValue(null);
    fireEvent.click(await screen.findByRole("button", { name: /Add music folder/ }));
    await waitFor(() => expect(commands.pickFolder).toHaveBeenCalled());
    expect(useAppStore.getState().view).toBe("setup");
    fireEvent.click(screen.getByRole("button", { name: "Skip for now" }));
    expect(useAppStore.getState().view).toBe("workspace");
  });
});
