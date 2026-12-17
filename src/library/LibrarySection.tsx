import { CircleAlert, FolderPlus, HardDrive, LoaderCircle, RefreshCw, Trash2, TriangleAlert, Unplug, X } from "lucide-react";
import type { RootDto } from "../bindings";
import { CAPTION } from "../ui";
import { useLibraryStore } from "../library-store";
import { ProgressBar } from "../components/ProgressBar";

const ICON_BUTTON =
  "grid size-6 flex-none cursor-pointer place-content-center rounded-sm text-bone-300 hover:bg-oxide-800 hover:text-bone-100 disabled:cursor-not-allowed disabled:text-bone-700";

function count(n: number): string {
  return n.toLocaleString("en-US");
}

/** One root: name and count, then a meta line for its state. Hover or focus swaps the count for Re-scan / Remove. */
function RootRow({ root }: { root: RootDto }) {
  const queue = useLibraryStore((s) => s.queue);
  const errors = useLibraryStore((s) => s.errorCounts[root.id] ?? 0);
  const { rescan, askRemove, askRebind, openErrors } = useLibraryStore.getState();
  const scanning = queue?.running === root.id;
  const queued = queue?.pending.includes(root.id) ?? false;
  const progress = scanning ? queue?.progress : null;
  const path = root.current_path ?? root.display_path;
  const readable = root.state === "online" || root.state === "unconfirmed";
  const dim = root.state === "offline" || root.state === "missing" || root.state === "unreadable";

  return (
    <li data-root={root.id} data-state={root.state} className="group grid gap-0.5 rounded-sm px-2 py-1.5 hover:bg-oxide-850 focus-within:bg-oxide-850">
      <div className="flex items-center gap-2.5">
        {root.state === "offline" ? (
          <Unplug aria-hidden size={16} strokeWidth={1.75} className="flex-none text-bone-500" />
        ) : (
          <HardDrive aria-hidden size={16} strokeWidth={1.75} className={`flex-none ${dim ? "text-bone-500" : "text-bone-300"}`} />
        )}
        <span title={path} className={`min-w-0 flex-1 truncate font-medium ${dim ? "text-bone-500" : "text-bone-100"}`}>
          {root.name}
        </span>
        <span className="flex flex-none items-center gap-0.5 group-hover:hidden group-focus-within:hidden">
          {queued ? (
            <span className="text-meta text-bone-500">queued</span>
          ) : progress ? (
            <span className="text-meta tabular-nums text-bone-500">
              {count(progress.files_done)} / {count(progress.files_found)}
            </span>
          ) : (
            <span className="text-meta tabular-nums text-bone-500">{count(root.track_count)}</span>
          )}
        </span>
        <span className="hidden flex-none items-center gap-0.5 group-hover:flex group-focus-within:flex">
          <button type="button" aria-label={`Re-scan ${root.name}`} title="Re-scan" disabled={root.state === "offline" || scanning || queued} onClick={() => void rescan(root.id)} className={ICON_BUTTON}>
            <RefreshCw aria-hidden size={14} strokeWidth={1.75} />
          </button>
          <button type="button" aria-label={`Remove ${root.name}`} title="Remove from library" onClick={() => askRemove(root.id)} className={ICON_BUTTON}>
            <Trash2 aria-hidden size={14} strokeWidth={1.75} />
          </button>
        </span>
      </div>

      <div className="flex min-w-0 items-center gap-1.5 pl-[26px] text-meta text-bone-500">
        {scanning ? (
          <>
            <LoaderCircle aria-hidden size={12} strokeWidth={1.75} className="flex-none animate-spin text-leader-amber" />
            <span className="truncate">Scanning · {root.volume_label} · {path}</span>
          </>
        ) : root.state === "offline" ? (
          <>
            <span className={`${CAPTION} flex-none rounded-xs border border-rule-strong px-1`}>Offline</span>
            <span className="truncate">Connect {root.volume_label}</span>
          </>
        ) : root.state === "unconfirmed" ? (
          <>
            <span className={`${CAPTION} flex-none rounded-xs border border-rule-strong px-1`}>Unconfirmed</span>
            <button type="button" onClick={() => askRebind(root)} className="cursor-pointer truncate text-left text-bone-300 underline decoration-rule-strong underline-offset-2 hover:text-bone-100">
              Is {root.volume_label} the same disk?
            </button>
          </>
        ) : root.state === "missing" ? (
          <>
            <CircleAlert aria-hidden size={12} strokeWidth={1.75} className="flex-none text-leader-red" />
            <span className="truncate">Folder missing from {root.volume_label}</span>
          </>
        ) : root.state === "unreadable" ? (
          <>
            <CircleAlert aria-hidden size={12} strokeWidth={1.75} className="flex-none text-leader-red" />
            <span className="truncate">{root.error ?? "Can’t read this folder"}</span>
          </>
        ) : (
          <span className="truncate">
            {root.volume_label} · {path}
          </span>
        )}
      </div>

      {scanning && progress && progress.percent !== null && progress.percent !== undefined && (
        <div className="pl-[26px] pt-0.5">
          <ProgressBar value={progress.percent} label={`Scanning ${root.name}`} />
        </div>
      )}
      {errors > 0 && !scanning && readable && (
        <button type="button" onClick={() => void openErrors(root.id)} className="flex cursor-pointer items-center gap-1.5 pl-[26px] text-left text-meta text-leader-red">
          <TriangleAlert aria-hidden size={12} strokeWidth={1.75} />
          {errors} file{errors === 1 ? "" : "s"} failed to scan
        </button>
      )}
    </li>
  );
}

/** Inline messages from the backend (nesting, covered folders, failures), dismissable. */
export function LibraryNotices() {
  const notices = useLibraryStore((s) => s.notices);
  const dismiss = useLibraryStore((s) => s.dismissNotice);
  if (notices.length === 0) return null;
  return (
    <ul aria-label="Library messages" className="m-0 grid list-none gap-1 p-0">
      {notices.map((n) => (
        <li key={n.id} role={n.tone === "error" ? "alert" : "status"} className={`flex items-start gap-2 rounded-sm bg-oxide-850 px-2 py-1.5 text-meta ${n.tone === "error" ? "text-leader-red" : "text-bone-300"}`}>
          {n.tone === "error" && <CircleAlert aria-hidden size={14} strokeWidth={1.75} className="mt-px flex-none" />}
          <span className="min-w-0 flex-1">{n.text}</span>
          <button type="button" aria-label="Dismiss message" onClick={() => dismiss(n.id)} className="grid size-4 flex-none cursor-pointer place-content-center text-bone-500 hover:text-bone-100">
            <X aria-hidden size={12} strokeWidth={1.75} />
          </button>
        </li>
      ))}
    </ul>
  );
}

/** The Library section of the shelf: caption + Add Music Folder, the roots, messages and the scan-errors entry. */
export function LibrarySection() {
  const roots = useLibraryStore((s) => s.roots);
  const adding = useLibraryStore((s) => s.adding);
  const errorTotal = useLibraryStore((s) => Object.values(s.errorCounts).reduce((a, b) => a + b, 0));
  const { addFolder, openErrors } = useLibraryStore.getState();
  return (
    <section aria-label="Library" className="hidden min-h-0 flex-1 flex-col gap-1 overflow-y-auto px-2 pb-2 lg:flex">
      <div className="flex h-8 items-center justify-between px-2 pt-2">
        <h2 className={`${CAPTION} m-0`}>Library</h2>
        <button type="button" aria-label="Add Music Folder" title="Add Music Folder" disabled={adding} onClick={() => void addFolder()} className={ICON_BUTTON}>
          <FolderPlus aria-hidden size={16} strokeWidth={1.75} />
        </button>
      </div>
      {roots.length === 0 ? (
        <p className="m-0 px-2 text-meta text-bone-500">No folders yet. Add the folder or drive that holds your music and sound effects; nothing in it is changed.</p>
      ) : (
        <ul aria-label="Library folders" className="m-0 grid list-none gap-0.5 p-0">
          {roots.map((r) => (
            <RootRow key={r.id} root={r} />
          ))}
        </ul>
      )}
      <LibraryNotices />
      {errorTotal > 0 && (
        <button
          type="button"
          onClick={() => void openErrors()}
          className="mt-1 flex h-8 cursor-pointer items-center gap-2.5 rounded-sm px-2 font-medium text-bone-300 hover:bg-oxide-850"
        >
          <TriangleAlert aria-hidden size={16} strokeWidth={1.75} className="text-leader-red" />
          <span className="flex-1 text-left">Scan errors</span>
          <span className="font-semibold tabular-nums text-leader-red">{errorTotal}</span>
        </button>
      )}
    </section>
  );
}

/** The 56 px rail's stand-in for the Library section: add a folder; an amber spinner while scanning. */
export function LibraryRail() {
  const adding = useLibraryStore((s) => s.adding);
  const scanning = useLibraryStore((s) => s.queue?.running != null);
  const { addFolder } = useLibraryStore.getState();
  return (
    <div className="grid justify-center gap-1 border-t border-rule p-2 lg:hidden">
      <button type="button" aria-label="Add folder" title="Add Music Folder" disabled={adding} onClick={() => void addFolder()} className={`${ICON_BUTTON} size-8`}>
        <FolderPlus aria-hidden size={16} strokeWidth={1.75} />
      </button>
      {scanning && <LoaderCircle role="img" aria-label="Scanning" size={16} strokeWidth={1.75} className="mx-auto animate-spin text-leader-amber" />}
    </div>
  );
}
