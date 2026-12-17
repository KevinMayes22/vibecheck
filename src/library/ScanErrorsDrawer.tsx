import { useEffect, useRef } from "react";
import { Copy, RefreshCw, TriangleAlert, X } from "lucide-react";
import { Button } from "../components/Button";
import { useLibraryStore } from "../library-store";
import { CAPTION } from "../ui";

const ICON_BUTTON =
  "grid size-7 flex-none cursor-pointer place-content-center rounded-sm text-bone-300 hover:bg-oxide-800 hover:text-bone-100";

function copy(text: string) {
  void navigator.clipboard?.writeText(text);
}

/** The per-file errors of one root (DESIGN.md: 540 px from the right edge, oxide-900, float shadow). */
export function ScanErrorsDrawer() {
  const open = useLibraryStore((s) => s.errorsOpen);
  const roots = useLibraryStore((s) => s.roots);
  const rootId = useLibraryStore((s) => s.errorsRoot);
  const errors = useLibraryStore((s) => s.errors);
  const { closeErrors, selectErrorsRoot, rescan } = useLibraryStore.getState();
  const closeButton = useRef<HTMLButtonElement>(null);
  // Focus moves into the drawer when it opens and returns to what opened it when it closes.
  useEffect(() => {
    if (!open) return;
    const before = document.activeElement as HTMLElement | null;
    closeButton.current?.focus();
    return () => before?.focus?.();
  }, [open]);
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") closeErrors();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, closeErrors]);
  if (!open) return null;
  const root = roots.find((r) => r.id === rootId);

  return (
    <aside aria-label="Scan errors" className="fixed inset-y-0 right-0 z-30 flex w-[540px] max-w-full flex-col border-l border-rule-strong bg-oxide-900 shadow-float">
      <header className="flex h-14 flex-none items-center gap-3 border-b border-rule px-5">
        <TriangleAlert aria-hidden size={18} strokeWidth={1.75} className="text-leader-red" />
        <h2 className="m-0 text-title font-semibold">Scan errors</h2>
        <span className="text-meta text-bone-500">
          {errors.length} file{errors.length === 1 ? "" : "s"}
        </span>
        <span className="grow" />
        {roots.length > 1 && (
          <label className="flex h-7 items-center gap-1.5 rounded-sm border border-rule-strong px-2 text-meta text-bone-300">
            <span>Root</span>
            <select
              aria-label="Root"
              value={rootId ?? ""}
              onChange={(e) => void selectErrorsRoot(Number(e.target.value))}
              className="cursor-pointer bg-oxide-900 font-medium text-bone-100 outline-none"
            >
              {roots.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.name}
                </option>
              ))}
            </select>
          </label>
        )}
        <button ref={closeButton} type="button" aria-label="Close scan errors" onClick={closeErrors} className={ICON_BUTTON}>
          <X aria-hidden size={16} strokeWidth={1.75} />
        </button>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto">
        {root && (
          <p className="m-0 border-b border-rule px-5 py-3 text-meta text-bone-300">
            From the last scan of <b className="font-medium text-bone-100">{root.name}</b>. These files were skipped; everything else is indexed and searchable.
          </p>
        )}
        {errors.length === 0 ? (
          <p className="m-0 px-5 py-6 text-bone-500">No scan errors for this folder.</p>
        ) : (
          <ul className="m-0 list-none p-0">
            {errors.map((e) => (
              <li key={e.id} className="flex items-start gap-3 border-b border-rule px-5 py-3">
                <div className="min-w-0 flex-1">
                  <p className="m-0 font-medium text-bone-100 [overflow-wrap:anywhere]">{e.error}</p>
                  <p className="m-0 mt-0.5 text-meta text-bone-500 [overflow-wrap:anywhere]">{e.location}</p>
                  <p className={`${CAPTION} m-0 mt-1`}>{new Date(e.at * 1000).toLocaleString()}</p>
                </div>
                <button type="button" aria-label={`Copy path of ${e.location}`} title="Copy path" onClick={() => copy(e.location)} className={ICON_BUTTON}>
                  <Copy aria-hidden size={14} strokeWidth={1.75} />
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>
      <footer className="flex h-14 flex-none items-center justify-between border-t border-rule px-5">
        <Button disabled={!root || root.state === "offline"} onClick={() => root && void rescan(root.id)}>
          <RefreshCw aria-hidden size={14} strokeWidth={1.75} />
          Re-scan {root?.name ?? ""}
        </Button>
        <Button variant="ghost" disabled={errors.length === 0} onClick={() => copy(errors.map((e) => `${e.location}\t${e.error}`).join("\n"))}>
          <Copy aria-hidden size={14} strokeWidth={1.75} />
          Copy list
        </Button>
      </footer>
    </aside>
  );
}
