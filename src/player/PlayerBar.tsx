import type { CSSProperties } from "react";
import {
  Archive,
  Crosshair,
  Download,
  FolderOpen,
  LoaderCircle,
  Pause,
  Play,
  RotateCcw,
  SkipBack,
  SkipForward,
  Star,
  Volume1,
  Volume2,
  VolumeX,
} from "lucide-react";
import { Button } from "../components/Button";
import { DragGrip } from "../components/DragGrip";
import { ProgressBar } from "../components/ProgressBar";
import { formatClock, percent } from "../format";
import { STRIP_LENGTH_TOLERANCE_SEC, bestStartSec, usePlayerStore } from "../player-store";
import type { PlayerTrack } from "../player-store";
import { useSearchStore } from "../search-store";
import { CAPTION } from "../ui";
import { SpliceStrip } from "./SpliceStrip";

const ICON_BUTTON =
  "grid size-7 flex-none cursor-pointer place-content-center rounded-sm text-bone-300 hover:bg-oxide-850 hover:text-bone-100 disabled:cursor-not-allowed disabled:text-bone-700 disabled:hover:bg-transparent";

/** "Pack › Song": the label badge; in a narrow window only the pack half truncates. */
function LabelBadge({ track }: { track: PlayerTrack }) {
  return (
    <span className="flex h-5 min-w-0 items-center gap-1.5 text-meta text-bone-500">
      <Archive aria-hidden size={12} strokeWidth={1.75} className="flex-none" />
      <span className={`${CAPTION} min-w-0 max-w-[10ch] truncate lg:max-w-[26ch]`}>{track.pack}</span>
      <span aria-hidden className="flex-none text-bone-700">
        ›
      </span>
      <span className="flex-none truncate text-bone-300">{track.name}</span>
    </span>
  );
}

function NowPlaying() {
  const track = usePlayerStore((s) => s.track);
  const toggleStar = usePlayerStore((s) => s.toggleStar);
  const listed = useSearchStore((s) => (track ? s.response?.rows.find((r) => r.group_id === track.groupId)?.starred : undefined));
  const starred = listed ?? track?.starred ?? false;
  if (!track) {
    return <div className="min-w-0 text-meta text-bone-500">Nothing playing. Pick a result to audition it.</div>;
  }
  return (
    <div className="flex min-w-0 items-center gap-2.5">
      <button
        type="button"
        aria-pressed={starred}
        aria-label={starred ? `Remove ${track.title} from shortlist` : `Add ${track.title} to shortlist`}
        title={starred ? "Remove from shortlist" : "Add to shortlist"}
        onClick={toggleStar}
        className={`${ICON_BUTTON} ${starred ? "text-bone-100" : ""}`}
      >
        <Star aria-hidden size={18} strokeWidth={1.75} fill={starred ? "currentColor" : "none"} />
      </button>
      <div className="grid min-w-0 gap-0.5">
        <span className="truncate text-body font-semibold text-bone-100" title={track.title}>
          {track.title}
        </span>
        <LabelBadge track={track} />
      </div>
    </div>
  );
}

/** Amber Archive icon, a bar, the percentage and Cancel: the centre while a nested pack's inner zip is being copied. */
function Preparing({ track, pack }: { track: PlayerTrack; pack: { done: number; total: number } | null }) {
  const cancel = usePlayerStore((s) => s.cancelPrepare);
  const pct = pack ? percent(pack.done, pack.total) : 0;
  return (
    <div className="flex min-w-0 items-center gap-2.5 text-meta text-bone-300">
      {pack ? (
        <Archive aria-hidden size={16} strokeWidth={1.75} className="flex-none text-leader-amber" />
      ) : (
        <LoaderCircle aria-hidden size={16} strokeWidth={1.75} className="flex-none animate-spin text-leader-amber" />
      )}
      <span className="min-w-0 flex-1">
        <span className="block truncate" role="status">
          <b className="font-medium text-bone-100">{pack ? "Preparing pack…" : "Loading…"}</b>{" "}
          {pack ? `${track.pack} · first play from this pack only` : track.title}
        </span>
        {pack && (
          <span className="mt-1.5 block">
            <ProgressBar value={pct} label="Preparing pack" />
          </span>
        )}
      </span>
      {pack && <span className="flex-none tabular-nums">{pct}%</span>}
      <Button variant="ghost" onClick={cancel}>
        Cancel
      </Button>
    </div>
  );
}

function Volume() {
  const volume = usePlayerStore((s) => s.volume);
  const muted = usePlayerStore((s) => s.muted);
  const setVolume = usePlayerStore((s) => s.setVolume);
  const toggleMute = usePlayerStore((s) => s.toggleMute);
  const shown = muted ? 0 : volume;
  const Icon = shown === 0 ? VolumeX : shown < 0.5 ? Volume1 : Volume2;
  return (
    <div className="mr-1.5 flex items-center gap-1.5 text-bone-300">
      <button type="button" aria-label={muted ? "Unmute" : "Mute"} aria-pressed={muted} title={muted ? "Unmute" : "Mute"} onClick={toggleMute} className={ICON_BUTTON}>
        <Icon aria-hidden size={16} strokeWidth={1.75} />
      </button>
      <input
        type="range"
        aria-label="Volume"
        min={0}
        max={100}
        value={Math.round(shown * 100)}
        onChange={(e) => setVolume(Number(e.target.value) / 100)}
        className="vc-range hidden w-[72px] lg:block"
        style={{ "--fill": `${Math.round(shown * 100)}%` } as CSSProperties}
      />
    </div>
  );
}

/** The persistent bottom player (DESIGN.md "Player bar"): 76 px, spanning the full window. */
export function PlayerBar() {
  const track = usePlayerStore((s) => s.track);
  const phase = usePlayerStore((s) => s.phase);
  const pack = usePlayerStore((s) => s.pack);
  const paused = usePlayerStore((s) => s.paused);
  const currentSec = usePlayerStore((s) => s.currentSec);
  const durationSec = usePlayerStore((s) => s.durationSec);
  const windows = usePlayerStore((s) => s.windows);
  const windowsFromMain = usePlayerStore((s) => s.windowsFromMain);
  const glide = usePlayerStore((s) => s.glide);
  const extracting = usePlayerStore((s) => s.extracting);
  const { toggle, step, seek, fromStart, jumpToBest, reveal, extract } = usePlayerStore.getState();
  const queue = useSearchStore((s) => s.response?.rows.length ?? 0);

  const ready = phase === "ready";
  const best = track ? bestStartSec(track, windows) : null;
  // A version of another length cannot reuse the Main's windows: it gets the plain scrubber.
  const mainLength = track?.rowDurationSec ?? null;
  const sameLength = !windowsFromMain || mainLength === null || durationSec === null || Math.abs(durationSec - mainLength) <= STRIP_LENGTH_TOLERANCE_SEC;
  const strip = sameLength ? windows : null;
  const PlayIcon = paused ? Play : Pause;

  return (
    <footer
      aria-label="Player"
      className="grid h-player flex-none grid-cols-[200px_minmax(0,1fr)_auto] items-center gap-x-4 border-t border-rule bg-oxide-900 px-3 lg:grid-cols-[300px_minmax(0,1fr)_312px] lg:gap-x-6 lg:px-5"
    >
      <NowPlaying />

      <div className="grid min-w-0 grid-cols-[auto_minmax(0,1fr)] items-center gap-4">
        <div className="flex items-center gap-1.5">
          <button type="button" aria-label="Previous result" title="Previous result (P)" disabled={queue === 0} onClick={() => step(-1)} className={ICON_BUTTON}>
            <SkipBack aria-hidden size={16} strokeWidth={1.75} />
          </button>
          <button
            type="button"
            aria-label={paused ? "Play" : "Pause"}
            title={paused ? "Play (Space)" : "Pause (Space)"}
            disabled={!ready}
            onClick={toggle}
            className="grid size-9 flex-none cursor-pointer place-content-center rounded-full bg-bone-100 text-oxide-950 hover:bg-bone-300 disabled:cursor-not-allowed disabled:bg-oxide-800 disabled:text-bone-700"
          >
            <PlayIcon aria-hidden size={18} strokeWidth={1.75} fill="currentColor" />
          </button>
          <button type="button" aria-label="Next result" title="Next result (N)" disabled={queue === 0} onClick={() => step(1)} className={ICON_BUTTON}>
            <SkipForward aria-hidden size={16} strokeWidth={1.75} />
          </button>
          <button type="button" aria-label="From start" title="From start" disabled={!ready} onClick={fromStart} className={ICON_BUTTON}>
            <RotateCcw aria-hidden size={16} strokeWidth={1.75} />
          </button>
        </div>
        {phase === "preparing" && track ? (
          <Preparing track={track} pack={pack} />
        ) : (
          <div className="grid min-w-0 grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-2.5">
            <time className="text-meta tabular-nums text-bone-300">{formatClock(ready ? currentSec : null)}</time>
            <SpliceStrip
              windows={ready ? strip : null}
              durationSec={ready ? durationSec : null}
              currentSec={currentSec}
              bestStartSec={best}
              glide={glide}
              disabled={!ready}
              onSeek={seek}
            />
            <time className="text-meta tabular-nums text-bone-500">{formatClock(ready ? durationSec : null)}</time>
          </div>
        )}
      </div>

      <div className="flex items-center justify-end gap-1">
        <Button
          variant="ghost"
          disabled={!ready || best === null}
          title="Jump to best window"
          aria-label={best === null ? "Jump to best window" : `Jump to best window at ${formatClock(best)}`}
          onClick={jumpToBest}
        >
          <Crosshair aria-hidden size={14} strokeWidth={1.75} className={ready && best !== null ? "text-mark" : ""} />
          <span className="hidden lg:inline">{best === null ? "Best" : `Best ${formatClock(best)}`}</span>
        </Button>
        <Volume />
        <button type="button" aria-label="Reveal in Explorer" title="Reveal in Explorer" disabled={!track} onClick={() => reveal()} className={ICON_BUTTON}>
          <FolderOpen aria-hidden size={16} strokeWidth={1.75} />
        </button>
        <button type="button" aria-label="Extract to…" title="Extract to…" disabled={!track || extracting} onClick={() => void extract()} className={ICON_BUTTON}>
          {extracting ? (
            <LoaderCircle aria-hidden size={16} strokeWidth={1.75} className="animate-spin text-leader-amber" />
          ) : (
            <Download aria-hidden size={16} strokeWidth={1.75} />
          )}
        </button>
        {track && <DragGrip large audioId={track.audioId} label={track.title} text="Drag out" />}
      </div>
    </footer>
  );
}
