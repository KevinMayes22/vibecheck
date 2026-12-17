import { useEffect } from "react";
import { CircleAlert, Info, Unplug, X } from "lucide-react";
import { useToastStore } from "../toast";

const LIFETIME_MS = 5000;

/** Bottom-right toast above the player bar (DESIGN.md: oxide-800, rule-strong, float shadow). */
export function Toaster() {
  const toast = useToastStore((s) => s.toast);
  const dismiss = useToastStore((s) => s.dismiss);
  useEffect(() => {
    if (!toast) return;
    const timer = setTimeout(dismiss, LIFETIME_MS);
    return () => clearTimeout(timer);
  }, [toast, dismiss]);
  if (!toast) return null;
  return (
    <div
      role="status"
      className="fixed bottom-24 right-5 z-50 flex max-w-[44ch] items-center gap-2.5 rounded-md border border-rule-strong bg-oxide-800 px-3.5 py-2.5 text-body text-bone-300 shadow-float"
    >
      {toast.tone === "offline" && <Unplug aria-hidden size={16} strokeWidth={1.75} className="flex-none text-bone-500" />}
      {toast.tone === "error" && <CircleAlert aria-hidden size={16} strokeWidth={1.75} className="flex-none text-leader-red" />}
      {toast.tone === "info" && <Info aria-hidden size={16} strokeWidth={1.75} className="flex-none text-bone-500" />}
      <span className="min-w-0">{toast.text}</span>
      <button
        type="button"
        aria-label="Dismiss"
        onClick={dismiss}
        className="ml-1 grid size-6 flex-none cursor-pointer place-content-center rounded-sm text-bone-500 hover:bg-oxide-850 hover:text-bone-100"
      >
        <X aria-hidden size={14} strokeWidth={1.75} />
      </button>
    </div>
  );
}
