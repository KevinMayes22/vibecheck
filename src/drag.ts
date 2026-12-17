import { commands } from "./bindings";
import { explain } from "./player-store";
import { useToastStore } from "./toast";

/** How far the pointer moves (CSS px) before a press on a drag handle becomes a drag. */
export const DRAG_THRESHOLD_PX = 4;

let requestSeq = 0;

/**
 * Native drag-out of one track to a DAW or Explorer, started from the pointer-down on a drag handle.
 *
 * The backend resolves the file (`drag_out_prepare`: the loose file, or a stable copy of a zip entry) while the
 * button is held; once the pointer has moved past the threshold and the file is ready, `start_drag_out` starts the OS
 * drag. The webview never names a path. If the button is released first, nothing is dragged.
 */
export function armDrag(audioId: number, x0: number, y0: number): void {
  let down = true;
  let moved = false;
  let ready = false;
  let started = false;

  const stop = () => {
    window.removeEventListener("pointermove", onMove, true);
    window.removeEventListener("pointerup", onUp, true);
    window.removeEventListener("pointercancel", onUp, true);
  };
  const start = () => {
    if (!down || !moved || !ready || started) return;
    started = true;
    stop();
    commands.startDragOut(audioId).catch((error: unknown) => useToastStore.getState().show(explain(error), "error"));
  };
  const onMove = (e: PointerEvent) => {
    if (moved || !down) return;
    if (Math.hypot(e.clientX - x0, e.clientY - y0) < DRAG_THRESHOLD_PX) return;
    moved = true;
    start();
  };
  const onUp = () => {
    down = false;
    stop();
  };

  window.addEventListener("pointermove", onMove, true);
  window.addEventListener("pointerup", onUp, true);
  window.addEventListener("pointercancel", onUp, true);
  commands.dragOutPrepare(`drag-${++requestSeq}`, audioId).then(
    () => {
      ready = true;
      start();
    },
    (error: unknown) => {
      stop();
      if (down) useToastStore.getState().show(explain(error), "error");
    },
  );
}
