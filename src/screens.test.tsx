import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

vi.mock("./bindings", async () => {
  const { bindings } = await import("./test-bindings");
  return { commands: bindings.commands, events: bindings.events };
});

import { App } from "./App";
import type { AppError, ModelStatusDto } from "./bindings";
import { device, engine, model, overview } from "./test-fixtures";
import { bindings, emit } from "./test-bindings";
import { useAppStore } from "./store";

const { commands } = bindings;
const initial = useAppStore.getState();

/** Boots the app against a backend whose models are `m`. */
async function boot(m: ModelStatusDto, tokenSet = false) {
  commands.modelsOverview.mockResolvedValue(overview(m, tokenSet));
  commands.engineState.mockResolvedValue(engine);
  commands.deviceGet.mockResolvedValue(device);
  render(<App />);
  await waitFor(() => expect(useAppStore.getState().view).not.toBeNull());
}

beforeEach(() => {
  vi.clearAllMocks();
  bindings.listeners.clear();
  useAppStore.setState(initial, true);
});

describe("Setup", () => {
  it("shows every file as Missing with one Download button sized from bytes_to_download", async () => {
    await boot(model());
    expect(await screen.findByRole("heading", { name: "Set up VibeCheck" })).toBeTruthy();
    const rows = screen.getAllByRole("listitem").filter((li) => li.dataset.state);
    expect(rows.map((r) => r.dataset.state)).toEqual(["missing", "missing", "missing", "missing"]);
    expect(screen.getByText("117.6 MB")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Download missing models (≈ 618 MB)" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Import from file…" })).toBeTruthy();
    expect(screen.getByTestId("device-badge").textContent).toContain("DirectML (GPU)");
  });

  it("shows Verifying files as 'Checking…', leaves them out of the size, and offers no download for them", async () => {
    await boot(model(["verifying", "verifying", "verifying", "verifying"]));
    expect(screen.getAllByText("Checking…")).toHaveLength(4);
    expect(screen.queryByRole("button", { name: /Download missing/ })).toBeNull();
  });

  it("shows Corrupt as a re-download button that starts the download", async () => {
    commands.modelDownload.mockResolvedValue(model());
    await boot(model(["corrupt", "ready", "ready", "ready"]));
    fireEvent.click(await screen.findByRole("button", { name: "Corrupt — click to re-download" }));
    expect(commands.modelDownload).toHaveBeenCalledWith("clap");
  });

  it("downloads on click, shows per-file and overall progress, and cancels", async () => {
    let finish: (m: ModelStatusDto) => void = () => {};
    commands.modelDownload.mockReturnValue(new Promise<ModelStatusDto>((r) => (finish = r)));
    await boot(model());
    fireEvent.click(await screen.findByRole("button", { name: /Download missing models/ }));
    expect(commands.modelDownload).toHaveBeenCalledWith("clap");
    expect(await screen.findByRole("heading", { name: "Downloading models" })).toBeTruthy();

    act(() =>
      emit("model-download-progress", {
        progress: {
          model_id: "clap",
          path: "text_model.onnx",
          phase: "downloading",
          file_done: 249_100_000,
          file_total: 498_200_000,
          overall_done: 300_000_000,
          overall_total: 617_900_000,
        },
      }),
    );
    expect(screen.getByRole("progressbar", { name: "text_model.onnx download" }).getAttribute("aria-valuenow")).toBe("50");
    expect(screen.getByRole("progressbar", { name: "Overall download" }).getAttribute("aria-valuenow")).toBe("48");
    expect(screen.getByText(/300\.0 MB of 617\.9 MB/)).toBeTruthy();

    act(() => emit("model-download-progress", { progress: { model_id: "clap", path: "text_model.onnx", phase: "verifying", file_done: 1, file_total: 1, overall_done: 1, overall_total: 2 } }));
    expect(screen.getByText("Checking…")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Cancel download" }));
    expect(commands.modelCancel).toHaveBeenCalledWith("clap");

    commands.modelsOverview.mockResolvedValue(overview(model(["ready", "ready", "ready", "ready"])));
    await act(async () => finish(model(["ready", "ready", "ready", "ready"])));
    expect(await screen.findByRole("heading", { name: "Models ready" })).toBeTruthy();
  });

  it("asks for terms or a token on needs_terms_or_token, opens the page, and retries with the token", async () => {
    const refused: AppError = { kind: "needs_terms_or_token", model_id: "clap", model_page_url: "https://huggingface.co/x/clap", token_sent: false };
    commands.modelDownload.mockRejectedValueOnce(refused).mockResolvedValue(model());
    await boot(model());
    fireEvent.click(await screen.findByRole("button", { name: /Download missing models/ }));
    expect(await screen.findByRole("heading", { name: "One model needs access" })).toBeTruthy();
    expect(screen.getByText(/requires accepting its terms on Hugging Face/)).toBeTruthy();
    expect(screen.getAllByText("Needs access").length).toBeGreaterThan(0);

    fireEvent.click(screen.getByRole("button", { name: "Open model page" }));
    expect(commands.openModelPage).toHaveBeenCalledWith("clap");

    expect(screen.queryByLabelText("Hugging Face token")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Enter token" }));
    fireEvent.change(screen.getByLabelText("Hugging Face token"), { target: { value: "hf_secret" } });
    fireEvent.click(screen.getByRole("button", { name: "Save and retry" }));
    await waitFor(() => expect(commands.tokenSet).toHaveBeenCalledWith("hf_secret"));
    await waitFor(() => expect(commands.modelDownload).toHaveBeenCalledTimes(2));
    expect(JSON.stringify(useAppStore.getState())).not.toContain("hf_secret");
  });

  it("opens the token field straight away and says so when the stored token was rejected", async () => {
    const refused: AppError = { kind: "needs_terms_or_token", model_id: "clap", model_page_url: "https://huggingface.co/x/clap", token_sent: true };
    commands.modelDownload.mockRejectedValue(refused);
    await boot(model(), true);
    fireEvent.click(await screen.findByRole("button", { name: /Download missing models/ }));
    expect(await screen.findByText(/rejected your token/)).toBeTruthy();
    expect(screen.getByLabelText("Hugging Face token")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Enter token" })).toBeNull();
  });

  it("imports picked files and reports what was rejected", async () => {
    commands.pickFiles.mockResolvedValue(["C:\\m\\audio_model.onnx"]);
    commands.modelImport.mockResolvedValue({
      imported: [],
      already_ready: [],
      rejected: [{ file: "audio_model.onnx", source: "C:\\m\\audio_model.onnx", reason: "hash mismatch" }],
      not_found: ["text_model.onnx"],
      status: model(),
    });
    await boot(model());
    fireEvent.click(await screen.findByRole("button", { name: "Import from file…" }));
    await waitFor(() => expect(commands.modelImport).toHaveBeenCalledWith("clap", ["C:\\m\\audio_model.onnx"]));
    const result = await screen.findByRole("list", { name: "Import result" });
    expect(within(result).getByText(/Rejected audio_model.onnx .*hash mismatch/)).toBeTruthy();
    expect(within(result).getByText(/Nothing usable found for text_model.onnx/)).toBeTruthy();
  });

  it("does not import when the picker is cancelled", async () => {
    commands.pickFiles.mockResolvedValue(null);
    await boot(model());
    fireEvent.click(await screen.findByRole("button", { name: "Import from file…" }));
    await waitFor(() => expect(commands.pickFiles).toHaveBeenCalled());
    expect(commands.modelImport).not.toHaveBeenCalled();
  });

  it("shows a failed download's message and leaves the button to retry", async () => {
    commands.modelDownload.mockRejectedValue({ kind: "other", message: "network unreachable" } satisfies AppError);
    await boot(model());
    fireEvent.click(await screen.findByRole("button", { name: /Download missing models/ }));
    expect((await screen.findByRole("alert")).textContent).toContain("network unreachable");
    expect(screen.getByRole("button", { name: /Download missing models/ })).toBeTruthy();
  });

  it("treats a cancelled download as quiet", async () => {
    commands.modelDownload.mockRejectedValue({ kind: "cancelled" } satisfies AppError);
    await boot(model());
    fireEvent.click(await screen.findByRole("button", { name: /Download missing models/ }));
    await waitFor(() => expect(useAppStore.getState().running).toBeNull());
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("re-reads the overview when the backend announces a status change", async () => {
    await boot(model());
    commands.modelsOverview.mockResolvedValue(overview(model(["ready", "ready", "ready", "ready"])));
    act(() => emit("model-status-changed", { status: model(["ready", "ready", "ready", "ready"]) }));
    expect(await screen.findByRole("heading", { name: "Models ready" })).toBeTruthy();
  });
});

describe("download consent", () => {
  it("never starts a download on boot, whatever state the models are in", async () => {
    for (const m of [model(), model(["corrupt", "ready", "ready", "ready"]), model(["ready", "ready", "ready", "ready"])]) {
      vi.clearAllMocks();
      useAppStore.setState(initial, true);
      await boot(m);
      act(() => useAppStore.getState().goto("workspace"));
      await act(() => new Promise((r) => setTimeout(r, 20)));
      expect(commands.modelDownload).not.toHaveBeenCalled();
      expect(commands.modelImport).not.toHaveBeenCalled();
      cleanup();
    }
  });

  it("saving a token in Settings without a pending refusal starts no download", async () => {
    await boot(model());
    act(() => useAppStore.getState().goto("settings"));
    await screen.findByRole("heading", { name: "Settings" });
    fireEvent.change(screen.getByLabelText(/Access token/), { target: { value: "hf_abc" } });
    fireEvent.click(screen.getByRole("button", { name: "Save token" }));
    await waitFor(() => expect(commands.tokenSet).toHaveBeenCalledWith("hf_abc"));
    await act(() => new Promise((r) => setTimeout(r, 20)));
    expect(commands.modelDownload).not.toHaveBeenCalled();
    expect(useAppStore.getState().running).toBeNull();
  });
});

describe("workspace banner", () => {
  async function toWorkspace(m: ModelStatusDto) {
    await boot(m);
    act(() => useAppStore.getState().goto("workspace"));
  }

  it("starts in the workspace without a banner when the model is ready", async () => {
    await boot(model(["ready", "ready", "ready", "ready"]));
    expect(await screen.findByRole("textbox", { name: "Search" })).toBeTruthy();
    expect(screen.queryByText(/click here to download/)).toBeNull();
  });

  it("shows 'Missing … click here to download', disables search with a tooltip, and downloads on click", async () => {
    commands.modelDownload.mockReturnValue(new Promise(() => {}));
    await toWorkspace(model());
    const banner = await screen.findByRole("button", { name: /Missing CLAP audio-text model — click here to download \(≈ 618 MB\)/ });
    expect((screen.getByLabelText("Search") as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByLabelText("Search").parentElement?.getAttribute("title")).toMatch(/off until the model is downloaded/);
    fireEvent.click(banner);
    expect(commands.modelDownload).toHaveBeenCalledWith("clap");
    expect(await screen.findByRole("heading", { name: "Downloading models" })).toBeTruthy();
  });

  it("shows checking while files are verified", async () => {
    await toWorkspace(model(["verifying", "ready", "ready", "ready"]));
    expect(await screen.findByText(/Checking/)).toBeTruthy();
    expect(screen.queryByText(/click here to download/)).toBeNull();
  });
});

describe("Settings → Models", () => {
  async function toSettings(m: ModelStatusDto, tokenSet = false) {
    await boot(m, tokenSet);
    act(() => useAppStore.getState().goto("settings"));
    await screen.findByRole("heading", { name: "Settings" });
  }

  it("shows the active device and sets the override", async () => {
    commands.deviceSet.mockResolvedValue({ ...device, preference: "cpu", active: { device: "cpu", label: "CPU" } });
    await toSettings(model(["ready", "ready", "ready", "ready"]));
    expect(screen.getByTestId("active-device").textContent).toContain("DirectML (GPU)");
    fireEvent.change(screen.getByLabelText("Device"), { target: { value: "cpu" } });
    await waitFor(() => expect(commands.deviceSet).toHaveBeenCalledWith("cpu"));
    expect((await screen.findByTestId("active-device")).textContent).toContain("CPU");
  });

  it("caption template is opt-in and saves the template text", async () => {
    const stored = {
      device: "auto" as const,
      caption_template: false,
      query_template: "This is a piece of music that sounds like: {query}",
      auto_rescan: true,
      extract_cache_limit_mb: 10240,
    };
    commands.settingsGet.mockResolvedValue(stored);
    commands.settingsSet.mockImplementation((s: unknown) => Promise.resolve(s));
    await toSettings(model(["ready", "ready", "ready", "ready"]));
    const toggle = screen.getByRole("checkbox", { name: "Caption template" });
    expect((toggle as HTMLInputElement).checked).toBe(false);
    expect((screen.getByLabelText("Template") as HTMLInputElement).disabled).toBe(true);
    fireEvent.click(toggle);
    await waitFor(() => expect(commands.settingsSet).toHaveBeenCalledWith({ ...stored, caption_template: true }));
    const field = await waitFor(() => {
      const f = screen.getByLabelText("Template") as HTMLInputElement;
      expect(f.disabled).toBe(false);
      return f;
    });
    fireEvent.change(field, { target: { value: "Music like {query}" } });
    fireEvent.blur(field);
    await waitFor(() =>
      expect(commands.settingsSet).toHaveBeenLastCalledWith({ ...stored, caption_template: true, query_template: "Music like {query}" }),
    );
  });

  it("auto-rescan is a setting, on by default", async () => {
    const stored = {
      device: "auto" as const,
      caption_template: false,
      query_template: "This is a piece of music that sounds like: {query}",
      auto_rescan: true,
      extract_cache_limit_mb: 10240,
    };
    commands.settingsGet.mockResolvedValue(stored);
    commands.settingsSet.mockImplementation((s: unknown) => Promise.resolve(s));
    await toSettings(model(["ready", "ready", "ready", "ready"]));
    const toggle = screen.getByRole("checkbox", { name: "Auto-rescan on start and drive connect" });
    expect((toggle as HTMLInputElement).checked).toBe(true);
    fireEvent.click(toggle);
    await waitFor(() => expect(commands.settingsSet).toHaveBeenCalledWith({ ...stored, auto_rescan: false }));
  });

  it("lists the files, the storage path, and opens the folder", async () => {
    await toSettings(model(["ready", "ready", "ready", "ready"]));
    expect(screen.getAllByText("Ready")).toHaveLength(4);
    expect(screen.getByTitle(/AppData/).textContent).toContain("VibeCheck/models");
    fireEvent.click(screen.getByRole("button", { name: /Open folder/ }));
    expect(commands.openModelsFolder).toHaveBeenCalled();
  });

  it("opens the third-party notices from About", async () => {
    await toSettings(model(["ready", "ready", "ready", "ready"]));
    fireEvent.click(screen.getByRole("button", { name: /Third-party notices/ }));
    expect(commands.openNotices).toHaveBeenCalled();
  });

  it("re-downloads a corrupt file from the panel", async () => {
    commands.modelDownload.mockResolvedValue(model());
    await toSettings(model(["ready", "corrupt", "ready", "ready"]));
    fireEvent.click(screen.getByRole("button", { name: "Corrupt — click to re-download" }));
    expect(commands.modelDownload).toHaveBeenCalledWith("clap");
  });

  it("saves and clears the Hugging Face token", async () => {
    await toSettings(model(["ready", "ready", "ready", "ready"]));
    fireEvent.change(screen.getByLabelText(/Access token/), { target: { value: "hf_abc" } });
    fireEvent.click(screen.getByRole("button", { name: "Save token" }));
    await waitFor(() => expect(commands.tokenSet).toHaveBeenCalledWith("hf_abc"));
    expect((screen.getByLabelText(/Access token/) as HTMLInputElement).value).toBe("");

    commands.modelsOverview.mockResolvedValue(overview(model(["ready", "ready", "ready", "ready"]), true));
    act(() => emit("model-status-changed", {}));
    fireEvent.click(await screen.findByRole("button", { name: "Clear token" }));
    await waitFor(() => expect(commands.tokenClear).toHaveBeenCalled());
  });
});
