import type { ReactNode } from "react";
import { CircleAlert, Cpu, LoaderCircle, RefreshCw, X } from "lucide-react";
import type { EngineStage } from "../bindings";
import { Button } from "../components/Button";
import { useLibraryStore } from "../library-store";
import { useAppStore } from "../store";

const ICON = { "aria-hidden": true, size: 16, strokeWidth: 1.75 } as const;

/** One line under the search head: icon, text, optional actions. `alert` announces it at once (failures). */
function Bar({ icon, children, actions, alert = false, live = true }: { icon: ReactNode; children: ReactNode; actions?: ReactNode; alert?: boolean; live?: boolean }) {
  return (
    <div
      role={alert ? "alert" : live ? "status" : undefined}
      className="flex min-h-10 w-full items-center gap-2.5 border-b border-rule bg-oxide-900 px-5 py-1.5 text-meta text-bone-300"
    >
      {icon}
      <span className="min-w-0">{children}</span>
      <span className="grow" />
      {actions && <span className="flex flex-none gap-2">{actions}</span>}
    </div>
  );
}

const STAGE_TEXT: Record<EngineStage, string> = {
  verifying: "Checking the model files…",
  text_encoder: "Starting the text encoder…",
  index: "Reading your library into memory…",
};

/**
 * Where the search engine stands while it is not simply ready: loading (search is off for a few seconds) or failed
 * (with the backend's message and the two things a user can do about it). Null otherwise.
 */
export function EngineBanner() {
  const engine = useAppStore((s) => s.engine);
  const device = useAppStore((s) => s.device);
  const setDevice = useAppStore((s) => s.setDevice);
  const openLogsFolder = useAppStore((s) => s.openLogsFolder);
  if (engine?.phase === "loading") {
    return (
      <Bar icon={<LoaderCircle {...ICON} className="animate-spin text-leader-amber" />}>
        <b className="font-medium text-bone-100">Getting ready.</b> {engine.stage ? STAGE_TEXT[engine.stage] : "Loading the search engine…"} Search turns on
        in a moment; your shortlist and playback already work.
      </Bar>
    );
  }
  if (engine?.phase === "failed") {
    return (
      <Bar
        alert
        icon={<CircleAlert {...ICON} className="text-leader-red" />}
        actions={
          <>
            {device && device.preference !== "cpu" && (
              <Button onClick={() => void setDevice("cpu")}>
                <Cpu aria-hidden size={14} strokeWidth={1.75} />
                Try on the CPU
              </Button>
            )}
            <Button variant="ghost" onClick={() => void openLogsFolder()}>
              Open logs folder
            </Button>
          </>
        }
      >
        <b className="font-medium text-bone-100">The search engine could not start.</b> {engine.message ?? "Unknown error."} Your shortlist and playback still
        work.
      </Bar>
    );
  }
  return null;
}

/** DirectML could not start and Automatic fell back to the CPU: say so once (dismissible), search still works. */
export function DeviceNotice() {
  const reason = useAppStore((s) => s.device?.active?.fallback_reason ?? null);
  const dismissed = useAppStore((s) => s.deviceNoticeDismissed);
  const dismiss = useAppStore((s) => s.dismissDeviceNotice);
  const goto = useAppStore((s) => s.goto);
  if (!reason || dismissed) return null;
  return (
    <Bar
      icon={<Cpu {...ICON} className="text-leader-amber" />}
      actions={
        <>
          <Button variant="ghost" onClick={() => goto("settings")}>
            Details
          </Button>
          <button
            type="button"
            aria-label="Dismiss"
            onClick={dismiss}
            className="grid size-7 flex-none cursor-pointer place-content-center rounded-sm text-bone-500 hover:bg-oxide-850 hover:text-bone-100"
          >
            <X aria-hidden size={14} strokeWidth={1.75} />
          </button>
        </>
      }
    >
      <b className="font-medium text-bone-100">Running on the CPU.</b> The GPU (DirectML) could not start, so searches and scans are slower than they need to be.
    </Bar>
  );
}

const n = (v: number) => v.toLocaleString("en-US");

/** While a scan runs, results only cover what is indexed so far: say how far along it is (search works meanwhile). */
export function IndexingBanner() {
  const queue = useLibraryStore((s) => s.queue);
  const roots = useLibraryStore((s) => s.roots);
  const progress = queue?.progress;
  if (!queue || queue.running === null || queue.running === undefined || !progress || progress.files_found === 0) return null;
  const name = roots.find((r) => r.id === queue.running)?.name ?? "your library";
  return (
    // Not a live region: the numbers change every few seconds and would be read out each time.
    <Bar live={false} icon={<RefreshCw {...ICON} className="animate-spin text-leader-amber" />}>
      Indexing <b className="font-medium text-bone-100">{name}</b> — checked <b className="font-medium tabular-nums text-bone-100">{n(progress.files_done)}</b> of about{" "}
      <span className="tabular-nums">{n(progress.files_found)}</span> tracks so far. Results update as the scan continues.
    </Bar>
  );
}
