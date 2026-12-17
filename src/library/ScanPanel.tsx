import { CircleStop, Clock, LoaderCircle } from "lucide-react";
import { ProgressBar } from "../components/ProgressBar";
import { useLibraryStore } from "../library-store";

function Line({ label, value, alert = false }: { label: string; value: string; alert?: boolean }) {
  return (
    <div className="flex items-baseline justify-between gap-3">
      <dt className="text-bone-300">{label}</dt>
      <dd className={`m-0 tabular-nums ${alert ? "font-semibold text-leader-red" : "text-bone-300"}`}>{value}</dd>
    </div>
  );
}

const n = (v: number) => v.toLocaleString("en-US");

/** The live scan block under the roots: progress, counters, the file in flight, what is queued next, Cancel. */
export function ScanPanel() {
  const queue = useLibraryStore((s) => s.queue);
  const roots = useLibraryStore((s) => s.roots);
  const cancel = useLibraryStore((s) => s.cancel);
  const speed = useLibraryStore((s) => s.speed);
  const progress = queue?.progress;
  if (!queue || queue.running === null || queue.running === undefined || !progress) return null;
  const name = (id: number) => roots.find((r) => r.id === id)?.name ?? "folder";
  const next = queue.pending[0];
  const pct = progress.percent ?? null;
  const listing = progress.phase === "starting" || progress.phase === "walking";

  return (
    <section aria-label="Scan progress" className="hidden gap-3 border-t border-rule px-4 py-3 text-meta lg:grid">
      <div>
        <div className="flex items-center gap-2 text-body font-medium text-bone-100">
          <LoaderCircle aria-hidden size={16} strokeWidth={1.75} className="flex-none animate-spin text-leader-amber" />
          <span className="min-w-0 flex-1 truncate">Scanning {name(queue.running)}</span>
          {pct !== null && <span className="tabular-nums text-bone-300">{pct}%</span>}
        </div>
        <div className="mt-2">{pct !== null ? <ProgressBar value={pct} label="Scan progress" thick /> : <p className="m-0 text-bone-500">Listing folders…</p>}</div>
      </div>
      <dl className="m-0 grid gap-1">
        <Line label="Indexed" value={n(progress.embedded)} />
        <Line label="Checked" value={listing ? "…" : `${n(progress.files_done)} / ${n(progress.files_found)}${progress.zips_done < progress.zips_found ? "+" : ""}`} />
        <Line label="Unchanged, skipped" value={n(progress.skipped)} />
        <Line label="Already indexed elsewhere" value={n(progress.duplicates)} />
        <Line label="Errors" value={n(progress.errors)} alert={progress.errors > 0} />
        {progress.zips_found > 0 && <Line label="Zips" value={`${n(progress.zips_done)} / ${n(progress.zips_found)}`} />}
        {speed !== null && <Line label="Speed" value={`${n(speed)} tracks/min`} />}
      </dl>
      {progress.current && (
        <p title={progress.current} className="m-0 break-words text-bone-500 [overflow-wrap:anywhere]">
          {progress.current}
        </p>
      )}
      {next !== undefined && (
        <p className="m-0 flex items-center gap-2 text-bone-500">
          <Clock aria-hidden size={14} strokeWidth={1.75} className="flex-none" />
          Queued next: {name(next)}
          {queue.pending.length > 1 ? ` and ${queue.pending.length - 1} more` : ""}
        </p>
      )}
      <button
        type="button"
        onClick={() => void cancel(queue.running as number)}
        className="inline-flex h-7 cursor-pointer items-center justify-center gap-1.5 rounded-sm border border-bone-700 px-2.5 text-body font-medium text-bone-100 hover:border-bone-300 hover:bg-oxide-850"
      >
        <CircleStop aria-hidden size={16} strokeWidth={1.75} />
        Stop after current file
      </button>
    </section>
  );
}
