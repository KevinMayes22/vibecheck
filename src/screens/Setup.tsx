import { CircleAlert, CircleStop, Download, FolderPlus, ShieldCheck, Upload } from "lucide-react";
import type { ModelStatusDto } from "../bindings";
import { AccessPrompt } from "../components/AccessPrompt";
import { Button } from "../components/Button";
import { DeviceBadge } from "../components/DeviceBadge";
import { ModelTable, OverallProgress } from "../components/ModelTable";
import { Wordmark } from "../components/Wordmark";
import { formatApproxMb } from "../format";
import { LibraryNotices } from "../library/LibrarySection";
import { useLibraryStore } from "../library-store";
import { defaultModel, useAppStore } from "../store";

function headline(model: ModelStatusDto, downloading: boolean, needsAccess: boolean) {
  if (downloading) {
    return { title: "Downloading models", lede: "You can keep this window open or close it — the download resumes where it stopped next time." };
  }
  if (needsAccess) {
    return {
      title: "One model needs access",
      lede: "Hugging Face refused the download. Accept the model’s terms on its page, or enter a token for an account that has.",
    };
  }
  if (model.state === "ready") {
    return {
      title: "Models ready",
      lede: "All parts are downloaded and verified. Next, point VibeCheck at a folder or drive with your music and sound effects — nothing in it is changed or moved.",
    };
  }
  return {
    title: "Set up VibeCheck",
    lede: "VibeCheck listens to your library with two AI models: one hears audio, one reads your search. They’re downloaded once from Hugging Face and run entirely on this PC.",
  };
}

/** Full-screen first-run Setup: consent, download, verify. All state comes from the backend mirror. */
export function Setup() {
  const overview = useAppStore((s) => s.overview);
  const device = useAppStore((s) => s.device);
  const running = useAppStore((s) => s.running);
  const progress = useAppStore((s) => s.progress);
  const access = useAppStore((s) => s.access);
  const importOutcome = useAppStore((s) => s.importOutcome);
  const error = useAppStore((s) => s.error);
  const { download, cancel, importFiles, saveTokenAndRetry, dismissAccess, openModelPage } = useAppStore.getState();

  const model = defaultModel(overview);
  if (!model) {
    return <SetupFrame device={device}>{error ? <ErrorLine message={error} /> : <p className="text-bone-500">Loading…</p>}</SetupFrame>;
  }

  const downloading = running?.modelId === model.id && running.kind === "download";
  const importing = running?.modelId === model.id && running.kind === "import";
  const busy = running !== null;
  const needsAccess = access !== null && access.modelId === model.id;
  const { title, lede } = headline(model, downloading, needsAccess);
  const verifying = model.files.some((f) => f.state === "verifying");

  return (
    <SetupFrame device={device}>
      <div>
        <h1 className="m-0 text-display font-semibold">{title}</h1>
        <p className="mt-2 max-w-[62ch] text-bone-300">{lede}</p>
      </div>
      {error && <ErrorLine message={error} />}
      {downloading && progress && <OverallProgress progress={progress} />}
      {needsAccess && access && (
        <AccessPrompt
          access={access}
          modelName={model.display_name}
          busy={busy}
          onOpenPage={() => void openModelPage(access.modelId)}
          onSaveAndRetry={(token) => void saveTokenAndRetry(access.modelId, token)}
          onCancel={dismissAccess}
        />
      )}
      <ModelTable
        model={model}
        progress={running?.modelId === model.id ? progress : null}
        busy={busy}
        needsAccess={needsAccess}
        onRedownload={() => void download(model.id)}
      />
      {importOutcome && <ImportResult outcome={importOutcome} />}
      {model.state === "ready" && <LibraryNotices />}
      <div className="flex items-center gap-2">
        {downloading ? (
          <Button large onClick={() => void cancel(model.id)}>
            <CircleStop aria-hidden size={16} strokeWidth={1.75} />
            Cancel download
          </Button>
        ) : model.state === "ready" ? (
          <AddFolderStep />
        ) : model.bytes_to_download > 0 ? (
          <Button variant="primary" large disabled={busy} onClick={() => void download(model.id)}>
            <Download aria-hidden size={16} strokeWidth={1.75} />
            Download missing models ({formatApproxMb(model.bytes_to_download)})
          </Button>
        ) : (
          verifying && <span className="text-bone-300">Checking files already on disk…</span>
        )}
        {model.state !== "ready" && (
          <Button variant={downloading ? "ghost" : "default"} large disabled={busy} onClick={() => void importFiles(model.id)}>
            <Upload aria-hidden size={16} strokeWidth={1.75} />
            {importing ? "Importing…" : "Import from file…"}
          </Button>
        )}
        <span className="grow" />
        {!downloading && overview && (
          <span className="truncate text-meta text-bone-500" title={overview.models_dir}>
            Saved to {overview.models_dir}
          </span>
        )}
      </div>
    </SetupFrame>
  );
}

/** The last Setup step once the models are ready: pick the library folder (its scan starts at once), or skip. */
function AddFolderStep() {
  const adding = useLibraryStore((s) => s.adding);
  const hasRoots = useLibraryStore((s) => s.roots.length > 0);
  const goto = useAppStore((s) => s.goto);
  const addFolder = useLibraryStore((s) => s.addFolder);
  return (
    <>
      <Button
        variant="primary"
        large
        disabled={adding}
        onClick={() =>
          void addFolder().then((added) => {
            if (added) goto("workspace");
          })
        }
      >
        <FolderPlus aria-hidden size={16} strokeWidth={1.75} />
        Add music folder…
      </Button>
      <Button variant={hasRoots ? "default" : "ghost"} large onClick={() => goto("workspace")}>
        {hasRoots ? "Continue" : "Skip for now"}
      </Button>
    </>
  );
}

function SetupFrame({ device, children }: { device: ReturnType<typeof useAppStore.getState>["device"]; children: React.ReactNode }) {
  return (
    <div className="grid h-screen grid-rows-[56px_minmax(0,1fr)_48px]">
      <header className="flex items-center border-b border-rule px-6">
        <Wordmark />
        <span className="grow" />
        <DeviceBadge device={device} />
      </header>
      <main className="grid content-start justify-center overflow-y-auto px-6 pb-8 pt-14">
        <div className="grid w-[720px] max-w-full gap-6">{children}</div>
      </main>
      <footer className="flex items-center gap-2 border-t border-rule px-6 text-meta text-bone-500">
        <ShieldCheck aria-hidden size={14} strokeWidth={1.75} />
        <span>Audio, searches and your library stay on this PC. VibeCheck goes online only to fetch the files above, when you click.</span>
      </footer>
    </div>
  );
}

function ErrorLine({ message }: { message: string }) {
  return (
    <p role="alert" className="m-0 flex items-start gap-2 text-leader-red">
      <CircleAlert aria-hidden size={16} strokeWidth={1.75} className="mt-0.5" />
      <span>{message}</span>
    </p>
  );
}

function ImportResult({ outcome }: { outcome: NonNullable<ReturnType<typeof useAppStore.getState>["importOutcome"]> }) {
  const lines = [
    outcome.imported.length > 0 && `Imported ${outcome.imported.join(", ")}.`,
    outcome.already_ready.length > 0 && `Already ready: ${outcome.already_ready.join(", ")}.`,
    ...outcome.rejected.map((r) => `Rejected ${r.file} from ${r.source}: ${r.reason}.`),
    outcome.not_found.length > 0 && `Nothing usable found for ${outcome.not_found.join(", ")}.`,
  ].filter((l): l is string => typeof l === "string");
  return (
    <ul aria-label="Import result" className="m-0 grid list-none gap-1 p-0 text-meta text-bone-300">
      {lines.map((l) => (
        <li key={l}>{l}</li>
      ))}
    </ul>
  );
}
