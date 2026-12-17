import { useEffect, useId } from "react";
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
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  return (
    <div className="fixed inset-0 z-40 grid place-content-center bg-oxide-950/70">
      <div role="dialog" aria-modal="true" aria-labelledby={titleId} className="grid w-[460px] max-w-[92vw] gap-3 rounded-md border border-rule-strong bg-oxide-900 p-5 shadow-float">
        <h2 id={titleId} className="m-0 text-title font-semibold">
          {title}
        </h2>
        <div className="grid gap-2 text-body text-bone-300">{children}</div>
        <div className="mt-2 flex flex-wrap justify-end gap-2">{actions}</div>
      </div>
    </div>
  );
}
