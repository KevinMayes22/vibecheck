import { CircleCheck, Download, LoaderCircle, Lock, RefreshCw } from "lucide-react";
import type { FileRoleDto, FileStateDto, FileStatusDto, ModelStatusDto } from "../bindings";
import { formatBytes, formatEta, formatRate, percent } from "../format";
import type { TransferProgress } from "../store";
import { CAPTION } from "../ui";
import { Button } from "./Button";
import { ProgressBar } from "./ProgressBar";

const ROLE_NAMES: Record<FileRoleDto, string> = {
  audio_encoder: "Audio encoder",
  text_encoder: "Text encoder",
  tokenizer: "Tokenizer",
  preprocessor_config: "Audio preprocessor settings",
};

interface Props {
  model: ModelStatusDto;
  /** Latest progress report while this model is being downloaded or imported. */
  progress: TransferProgress | null;
  /** True while an operation runs on this model. */
  busy: boolean;
  /** A 401/403 stopped the download: missing files read "Needs access". */
  needsAccess?: boolean;
  /** Narrow status column, as in Settings. */
  compact?: boolean;
  onRedownload: () => void;
}

/** The row's state with progress folded in: a report only speaks for the file it names. */
function effectiveState(file: FileStatusDto, progress: TransferProgress | null, busy: boolean): FileStateDto {
  if (busy && progress && progress.path === file.path) {
    return progress.phase === "downloading" ? "downloading" : "verifying";
  }
  return file.state;
}

export function ModelTable({ model, progress, busy, needsAccess = false, compact = false, onRedownload }: Props) {
  const cols = compact ? "grid-cols-[minmax(0,1fr)_92px_140px]" : "grid-cols-[minmax(0,1fr)_92px_252px]";
  return (
    <div>
      <div className={`grid ${cols} h-7 items-center gap-x-4`}>
        <span className={CAPTION}>Part</span>
        <span className={`${CAPTION} text-right`}>Size</span>
        <span className={`${CAPTION} text-right`}>Status</span>
      </div>
      <ul aria-label={`${model.display_name} files`} className="m-0 list-none border-t border-rule-strong p-0">
        {model.files.map((file) => {
          const state = effectiveState(file, progress, busy);
          return (
            <li
              key={file.path}
              className={`grid ${cols} min-h-14 items-center gap-x-4 border-b border-rule py-2`}
              data-state={state}
            >
              <div className="grid min-w-0 gap-0.5">
                <b className="font-medium">{ROLE_NAMES[file.role]}</b>
                <span className="truncate text-meta text-bone-500">
                  {file.path} · {model.id}
                </span>
              </div>
              <span className="text-right tabular-nums text-bone-300">{formatBytes(file.size)}</span>
              <div className="grid justify-items-end gap-1.5">
                <FileStatus
                  file={file}
                  state={state}
                  progress={progress}
                  busy={busy}
                  needsAccess={needsAccess}
                  onRedownload={onRedownload}
                />
              </div>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

interface StatusProps {
  file: FileStatusDto;
  state: FileStateDto;
  progress: TransferProgress | null;
  busy: boolean;
  needsAccess: boolean;
  onRedownload: () => void;
}

function FileStatus({ file, state, progress, busy, needsAccess, onRedownload }: StatusProps) {
  switch (state) {
    case "ready":
      return (
        <span className="inline-flex items-center gap-1.5 text-meta font-medium text-leader-green">
          <CircleCheck aria-hidden size={14} strokeWidth={1.75} />
          Ready
        </span>
      );
    case "verifying":
      return (
        <span className="inline-flex items-center gap-1.5 text-meta font-medium text-leader-amber">
          <LoaderCircle aria-hidden size={14} strokeWidth={1.75} className="animate-spin" />
          Checking…
        </span>
      );
    case "downloading": {
      const active = progress?.path === file.path ? progress : null;
      const done = active?.file_done ?? file.partial_bytes;
      const total = active?.file_total ?? file.size;
      const pct = percent(done, total);
      return (
        <>
          <span className="inline-flex items-center gap-1.5 text-meta font-medium text-leader-amber">
            <Download aria-hidden size={14} strokeWidth={1.75} />
            Downloading · <span className="tabular-nums">{pct}%</span>
          </span>
          <ProgressBar value={pct} label={`${file.path} download`} />
          <span className="text-meta tabular-nums text-bone-500">
            {formatBytes(done)} of {formatBytes(total)}
            {active?.bytesPerSec ? ` · ${formatRate(active.bytesPerSec)}` : ""}
          </span>
        </>
      );
    }
    case "corrupt":
      return (
        <>
          <Button variant="danger" onClick={onRedownload} disabled={busy}>
            <RefreshCw aria-hidden size={14} strokeWidth={1.75} />
            Corrupt — click to re-download
          </Button>
          <span className="max-w-[44ch] text-right text-meta text-bone-500">
            Checksum didn’t match the pinned SHA-256 — the file was discarded. Re-downloading resumes cleanly.
          </span>
        </>
      );
    case "missing":
      if (needsAccess) {
        return (
          <span className="inline-flex items-center gap-1.5 text-meta font-medium text-bone-100">
            <Lock aria-hidden size={14} strokeWidth={1.75} />
            Needs access
          </span>
        );
      }
      return (
        <>
          <span className="inline-flex items-center gap-1.5 text-meta font-medium text-bone-500">
            <Download aria-hidden size={14} strokeWidth={1.75} />
            Missing
          </span>
          {file.partial_bytes > 0 && (
            <span className="text-meta tabular-nums text-bone-500">{formatBytes(file.partial_bytes)} kept to resume</span>
          )}
        </>
      );
  }
}

/** Overall line + bar for a running download. */
export function OverallProgress({ progress }: { progress: TransferProgress }) {
  const pct = percent(progress.overall_done, progress.overall_total);
  const eta = formatEta(progress.overall_total - progress.overall_done, progress.bytesPerSec);
  return (
    <div className="grid gap-2 pb-1">
      <div className="flex items-center gap-2">
        <b className="font-semibold">Overall</b>
        <span className="grow" />
        <span className="tabular-nums text-bone-300">
          {formatBytes(progress.overall_done)} of {formatBytes(progress.overall_total)}
          {eta ? ` · ${eta}` : ""}
        </span>
      </div>
      <ProgressBar value={pct} label="Overall download" thick />
    </div>
  );
}
