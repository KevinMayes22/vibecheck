import { useEffect } from "react";
import { Star } from "lucide-react";
import { ShortlistTable } from "../search/ResultsTable";
import { useSearchStore } from "../search-store";
import { Shell } from "./Shell";

/** The shortlist view (VC-19): starred tracks, newest first. Reloads on entry, so changes made elsewhere show. */
export function Shortlist() {
  const count = useSearchStore((s) => s.shortlist.length);
  const refreshShortlist = useSearchStore((s) => s.refreshShortlist);
  useEffect(() => {
    void refreshShortlist();
  }, [refreshShortlist]);
  return (
    <Shell current="shortlist">
      <header className="flex h-12 flex-none items-center gap-2.5 border-b border-rule px-5">
        <Star aria-hidden size={16} strokeWidth={1.75} className="text-bone-300" />
        <h2 className="m-0 text-title font-semibold text-bone-100">Shortlist</h2>
        <span className="text-meta tabular-nums text-bone-500">{count}</span>
      </header>
      <ShortlistTable />
    </Shell>
  );
}
