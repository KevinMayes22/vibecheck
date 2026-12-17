import { useEffect, useRef, useState } from "react";
import type { KeyboardEvent, PointerEvent } from "react";
import type { WindowScoreDto } from "../bindings";
import { SEEK_STEP_SEC } from "../player-store";
import { formatClock } from "../format";

/** `color-mix` of the bone ink at `alpha` (0-1) over nothing: the strip's ink steps, from tokens only. */
function ink(alpha: number): string {
  return `color-mix(in oklab, var(--color-bone-100) ${Math.round(alpha * 100)}%, transparent)`;
}

/** The best window's start comes from the backend as a float; match it to a window by tolerance, not equality. */
const BEST_TOLERANCE_SEC = 0.05;

interface Props {
  /** One entry per indexed window, or null for a plain scrubber (no scores for this track). */
  windows: WindowScoreDto[] | null;
  durationSec: number | null;
  currentSec: number;
  /** Where the best window starts (the mark tick). */
  bestStartSec: number | null;
  /** Bumped by "Best": the playhead glides to its new place instead of jumping. */
  glide: number;
  disabled: boolean;
  onSeek: (sec: number) => void;
}

/**
 * The signature timeline (DESIGN.md "Splice strip"): the track's windows spliced end to end, each positioned by its
 * start and length over the duration, its height and ink saying how well it matches the query. The best window is
 * marked with a tick and a bar, the playhead is a 2 px mark line. Without scores it is a plain scrubber.
 */
export function SpliceStrip({ windows, durationSec, currentSec, bestStartSec, glide, disabled, onSeek }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const [gliding, setGliding] = useState(false);
  const seen = useRef(glide);
  useEffect(() => {
    if (glide === seen.current) return;
    seen.current = glide;
    setGliding(true);
    const timer = setTimeout(() => setGliding(false), 260);
    return () => clearTimeout(timer);
  }, [glide]);

  const duration = durationSec !== null && durationSec > 0 ? durationSec : null;
  const at = (sec: number) => (duration === null ? 0 : Math.min(100, Math.max(0, (sec / duration) * 100)));
  const best = bestStartSec === null || windows === null ? null : windows.find((w) => w.start_sec !== null && Math.abs(w.start_sec - bestStartSec) < BEST_TOLERANCE_SEC) ?? null;

  const seekTo = (e: PointerEvent<HTMLDivElement>) => {
    const rect = box.current?.getBoundingClientRect();
    if (!rect || rect.width === 0 || duration === null) return;
    onSeek(Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width)) * duration);
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = e.key === "ArrowRight" || e.key === "ArrowUp" ? SEEK_STEP_SEC : e.key === "ArrowLeft" || e.key === "ArrowDown" ? -SEEK_STEP_SEC : 0;
    if (step === 0) return;
    e.preventDefault();
    onSeek(currentSec + step);
  };

  return (
    <div
      ref={box}
      role="slider"
      aria-label="Seek"
      aria-orientation="horizontal"
      aria-valuemin={0}
      aria-valuemax={Math.round(duration ?? 0)}
      aria-valuenow={Math.round(currentSec)}
      aria-valuetext={`${formatClock(currentSec)} of ${formatClock(duration)}`}
      aria-disabled={disabled}
      tabIndex={disabled ? -1 : 0}
      onKeyDown={disabled ? undefined : onKeyDown}
      onPointerDown={(e) => {
        if (disabled || e.button !== 0) return;
        e.currentTarget.setPointerCapture?.(e.pointerId);
        seekTo(e);
      }}
      onPointerMove={(e) => {
        if (!disabled && e.buttons === 1) seekTo(e);
      }}
      className={`relative h-[34px] min-w-0 touch-none select-none ${disabled ? "cursor-not-allowed opacity-60" : "cursor-pointer"}`}
    >
      {windows === null || duration === null ? (
        <span aria-hidden className="absolute inset-x-0 bottom-[15px] h-1 overflow-hidden rounded-xs bg-rule-strong">
          <span className="block h-full bg-bone-300" style={{ width: `${at(currentSec)}%` }} />
        </span>
      ) : (
        windows.map((w, i) => {
          if (w.start_sec === null || w.len_sec === null) return null;
          const s = Math.min(1, Math.max(0, w.s ?? 0));
          const played = w.start_sec < currentSec;
          return (
            <span
              key={i}
              data-window={w.start_sec}
              data-played={played || undefined}
              className="absolute bottom-[5px] rounded-[1px]"
              style={{
                left: `${at(w.start_sec)}%`,
                width: `max(2px, calc(${at(w.start_sec + w.len_sec) - at(w.start_sec)}% - 1px))`,
                height: `${5 + 17 * s}px`,
                backgroundColor: ink(played ? 0.34 + 0.5 * s : 0.16 + 0.34 * s),
              }}
            />
          );
        })
      )}
      {best && best.start_sec !== null && best.len_sec !== null && (
        <>
          <span
            aria-hidden
            data-best-bar
            className="absolute bottom-px h-0.5 rounded-[1px] bg-mark"
            style={{ left: `${at(best.start_sec)}%`, width: `max(2px, calc(${at(best.start_sec + best.len_sec) - at(best.start_sec)}% - 1px))` }}
          />
          <span
            aria-hidden
            data-best-tick
            className="absolute top-0 size-0 -translate-x-[5px] border-x-[5px] border-t-[6px] border-x-transparent border-t-mark"
            style={{ left: `${at(best.start_sec)}%` }}
          />
        </>
      )}
      {duration !== null && (
        <span
          aria-hidden
          data-playhead
          className={`absolute bottom-0 top-1 w-0.5 -translate-x-px rounded-[1px] bg-mark ${gliding ? "transition-[left] duration-panel ease-out-expo" : ""}`}
          style={{ left: `${at(currentSec)}%` }}
        />
      )}
    </div>
  );
}
