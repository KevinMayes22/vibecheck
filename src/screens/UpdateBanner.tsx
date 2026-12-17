import type { ReactNode } from "react";
import { CircleArrowUp, LoaderCircle, RefreshCw } from "lucide-react";
import { Button } from "../components/Button";
import { formatApproxMb, percent } from "../format";
import { useAppStore } from "../store";

function Bar({ icon, children, actions }: { icon: ReactNode; children: ReactNode; actions?: ReactNode }) {
  return (
    <div
      role="status"
      className="flex min-h-10 w-full items-center gap-2.5 border-b border-rule bg-oxide-900 px-5 py-1.5 text-meta text-bone-300"
    >
      {icon}
      <span className="min-w-0">{children}</span>
      <span className="grow" />
      {actions && <span className="flex flex-none gap-2">{actions}</span>}
    </div>
  );
}

const ICON = { "aria-hidden": true, size: 16, strokeWidth: 1.75 } as const;

/**
 * The model update prompt (VC-21): "Updated model available — your library will be re-indexed" (Update / Later), then
 * the download, the background re-index and the switch, exactly as the backend reports them. Null when there is
 * nothing to show.
 */
export function UpdateBanner() {
  const update = useAppStore((s) => s.update);
  const progress = useAppStore((s) => s.progress);
  const startUpdate = useAppStore((s) => s.startUpdate);
  const updateLater = useAppStore((s) => s.updateLater);
  const switchNow = useAppStore((s) => s.switchNow);
  if (!update || update.phase === "none") return null;
  if (update.phase === "available" && update.dismissed) return null;

  const name = <b className="font-medium text-bone-100">{update.to_display_name ?? update.to_model_id}</b>;
  const size = update.download_bytes > 0 ? ` (${formatApproxMb(update.download_bytes)})` : "";
  const spin = <LoaderCircle {...ICON} className="animate-spin text-leader-amber" />;

  switch (update.phase) {
    case "available":
      return (
        <Bar
          icon={<CircleArrowUp {...ICON} className="text-leader-amber" />}
          actions={
            <>
              <Button variant="primary" onClick={() => void startUpdate()}>
                Update
              </Button>
              <Button variant="ghost" onClick={() => void updateLater()}>
                Later
              </Button>
            </>
          }
        >
          Updated model available{size} — your library will be re-indexed. Search keeps working meanwhile.
        </Bar>
      );
    case "paused":
      return (
        <Bar
          icon={<CircleArrowUp {...ICON} className="text-leader-amber" />}
          actions={
            <Button variant="primary" onClick={() => void startUpdate()}>
              Resume
            </Button>
          }
        >
          The update to {name} is paused{size}. Search keeps using the current model.
        </Bar>
      );
    case "downloading": {
      const mine = progress && progress.model_id === update.to_model_id;
      const pct = mine ? ` — ${percent(progress.overall_done, progress.overall_total)}%` : "";
      return (
        <Bar icon={spin}>
          Downloading {name}
          {pct}. Search keeps using the current model.
        </Bar>
      );
    }
    case "reindexing":
      return (
        <Bar icon={<RefreshCw {...ICON} className="animate-spin text-leader-amber" />}>
          Re-indexing your library with {name}: {update.roots_done} of {update.roots_total} folders done
          {update.tracks_left > 0 ? `, ${update.tracks_left.toLocaleString("en-US")} tracks to go` : ""}. Search keeps
          using the current model until it is finished.
        </Bar>
      );
    case "waiting_for_drives":
      return (
        <Bar
          icon={<CircleArrowUp {...ICON} className="text-leader-amber" />}
          actions={
            <Button variant="primary" onClick={() => void switchNow()}>
              Switch now
            </Button>
          }
        >
          {update.offline_drives.length > 0 ? (
            <>
              Every connected folder is re-indexed with {name}. Connect {update.offline_drives.join(", ")} to finish, or
              switch now: their tracks stay out of search until they are re-indexed.
            </>
          ) : (
            <>Your library is re-indexed with {name}.</>
          )}
        </Bar>
      );
    case "switching":
      return <Bar icon={spin}>Switching to {name}…</Bar>;
  }
}
