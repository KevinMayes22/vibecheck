import { GripVertical } from "lucide-react";
import { armDrag } from "../drag";

interface Props {
  audioId: number;
  /** What the handle drags, for the accessible name ("Drag Hollow Chapel Main"). */
  label: string;
  disabled?: boolean;
  /** The word beside the grip, shown from 1024 px up; none = grip only. */
  text?: string;
  /** The player's handle is taller and bolder than the one in a row. */
  large?: boolean;
}

/** The dashed drag source (DESIGN.md: the one dashed border). A press-and-move starts the native file drag (drag.ts). */
export function DragGrip({ audioId, label, disabled = false, text, large = false }: Props) {
  const size = large ? "h-[30px] gap-1.5 border-bone-500 pl-1.5 pr-2.5 font-medium text-bone-100" : "h-6 gap-0.5 border-bone-700 px-1 text-bone-300";
  return (
    <span
      role="button"
      // A drag needs a pointer, so the grip is no tab stop: from the keyboard, Reveal in Explorer and Extract to… do the job.
      tabIndex={-1}
      aria-disabled={disabled}
      aria-label={`Drag ${label}`}
      title="Drag into your DAW or NLE"
      onClick={(e) => e.stopPropagation()}
      onPointerDown={(e) => {
        e.stopPropagation();
        if (disabled || e.button !== 0) return;
        e.preventDefault(); // no text selection while pressing; the drag itself is the OS's
        armDrag(audioId, e.clientX, e.clientY);
      }}
      className={`flex flex-none cursor-grab items-center whitespace-nowrap rounded-xs border border-dashed text-meta hover:border-bone-300 hover:text-bone-100 aria-disabled:cursor-not-allowed aria-disabled:border-bone-700 aria-disabled:text-bone-700 ${size}`}
    >
      <GripVertical aria-hidden size={large ? 14 : 12} strokeWidth={1.75} />
      {text !== undefined && <span className="hidden lg:inline">{text}</span>}
    </span>
  );
}
