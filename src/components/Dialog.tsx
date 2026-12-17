import { useEffect, useId, useRef } from "react";
import type { ReactNode } from "react";

interface Props {
  title: string;
  onClose: () => void;
  children: ReactNode;
  /** Buttons, right-aligned. */
  actions: ReactNode;
}

/** A modal question (DESIGN.md: oxide-900 panel, rule-strong edge, float shadow). Escape closes it. */
export function Dialog({ title, onClose, children, actions }: Props) {
  const titleId = useId();
  const box = useRef<HTMLDivElement>(null);
  // Focus moves into the dialog (the button marked data-initial-focus, else the last one: the primary action) and returns to what had it before.
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    const buttons = box.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)");
    const primary = Array.from(buttons ?? []).find((b) => b.dataset.initialFocus !== undefined) ?? buttons?.[buttons.length - 1];
    primary?.focus();
    return () => before?.focus?.();
  }, []);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
      if (e.key !== "Tab" || !box.current) return;
      // The dialog is modal: Tab cycles inside it.
      const items = Array.from(box.current.querySelectorAll<HTMLElement>("button:not(:disabled), [href], input, select, textarea, [tabindex]:not([tabindex='-1'])"));
      const first = items[0];
      const last = items[items.length - 1];
      if (!first || !last) return;
      if (!box.current.contains(document.activeElement)) {
        e.preventDefault();
        first.focus();
      } else if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  return (
    <div className="fixed inset-0 z-40 grid place-content-center bg-oxide-950/70">
      <div ref={box} role="dialog" aria-modal="true" aria-labelledby={titleId} className="grid w-[460px] max-w-[92vw] gap-3 rounded-md border border-rule-strong bg-oxide-900 p-5 shadow-float">
        <h2 id={titleId} className="m-0 text-title font-semibold">
          {title}
        </h2>
        <div className="grid gap-2 text-body text-bone-300">{children}</div>
        <div className="mt-2 flex flex-wrap justify-end gap-2">{actions}</div>
      </div>
    </div>
  );
}
