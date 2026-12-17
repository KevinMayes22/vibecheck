/** Presentation helpers: sizes, percentages, transfer rate. No business rules. */

/** "117.6 MB", "2.1 MB", "1 KB", "512 B". Decimal units, as the mocks and the model manifest sizes use. */
export function formatBytes(bytes: number): string {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  if (bytes >= 1e6) return `${(bytes / 1e6).toFixed(1)} MB`;
  if (bytes >= 1e3) return `${Math.round(bytes / 1e3)} KB`;
  return `${Math.max(0, Math.round(bytes))} B`;
}

/** "≈ 618 MB": the whole-megabyte size on the Download button. */
export function formatApproxMb(bytes: number): string {
  return `≈ ${Math.max(1, Math.round(bytes / 1e6)).toLocaleString("en-US")} MB`;
}

/** Whole percent of `done` in `total`, clamped to 0-100. */
export function percent(done: number, total: number): number {
  if (total <= 0) return 0;
  return Math.min(100, Math.max(0, Math.floor((done / total) * 100)));
}

/** "38.6 MB/s". */
export function formatRate(bytesPerSec: number): string {
  return `${(bytesPerSec / 1e6).toFixed(1)} MB/s`;
}

/** "about 1 min left", "about 40 s left"; empty when the rate is unknown. */
export function formatEta(remainingBytes: number, bytesPerSec: number | null): string {
  if (bytesPerSec === null || bytesPerSec <= 0 || remainingBytes <= 0) return "";
  const seconds = remainingBytes / bytesPerSec;
  if (seconds < 5) return "a few seconds left";
  if (seconds < 60) return `about ${Math.round(seconds / 5) * 5} s left`;
  return `about ${Math.round(seconds / 60)} min left`;
}

/** A running transfer-rate estimate. */
export interface RateSample {
  at: number;
  done: number;
  bytesPerSec: number | null;
}

/** Folds a new `done` reading into the estimate (exponential smoothing; samples closer than 250 ms are skipped). */
export function nextRate(prev: RateSample | null, done: number, now: number): RateSample {
  if (prev === null || done < prev.done) return { at: now, done, bytesPerSec: null };
  const dt = (now - prev.at) / 1000;
  if (dt < 0.25) return prev;
  const instant = (done - prev.done) / dt;
  const bytesPerSec = prev.bytesPerSec === null ? instant : prev.bytesPerSec * 0.7 + instant * 0.3;
  return { at: now, done, bytesPerSec };
}

/** "3:24", "0:07", "1:02:05" from seconds; "—" when unknown. */
export function formatClock(seconds: number | null | undefined): string {
  if (seconds === null || seconds === undefined || !Number.isFinite(seconds) || seconds < 0) return "—";
  const total = Math.floor(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = String(total % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}
