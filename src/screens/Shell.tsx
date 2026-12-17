import type { ReactNode } from "react";
import { ChevronRight, CircleAlert, LoaderCircle, Search, Settings as SettingsIcon, Star } from "lucide-react";
import { LibraryRail, LibrarySection } from "../library/LibrarySection";
import { ScanPanel } from "../library/ScanPanel";
import { PlayerBar } from "../player/PlayerBar";
import { SearchPane } from "../search/SearchPane";
import { useSearchStore } from "../search-store";
import { Wordmark } from "../components/Wordmark";
import { DeviceNotice, EngineBanner, IndexingBanner } from "./Banners";
import { UpdateBanner } from "./UpdateBanner";
import { formatApproxMb, percent } from "../format";
import { defaultModel, useAppStore } from "../store";
import type { View } from "../store";

function NavItem({ view, current, icon, label }: { view: View; current: View; icon: ReactNode; label: string }) {
  const goto = useAppStore((s) => s.goto);
  const on = view === current;
  return (
    <button
      type="button"
      aria-current={on ? "page" : undefined}
      title={label}
      onClick={() => goto(view)}
      className={`flex h-8 cursor-pointer items-center justify-center gap-2.5 rounded-sm px-0 font-medium lg:justify-start lg:px-2 ${
        on ? "bg-oxide-800 text-bone-100" : "text-bone-300 hover:bg-oxide-850"
      }`}
    >
      {icon}
      <span className="hidden lg:inline">{label}</span>
    </button>
  );
}

/** Shelf + work area. Narrow-first: the 56 px icon rail, widening to the 248 px shelf at `lg` (1024 px). */
export function Shell({ current, children }: { current: View; children: ReactNode }) {
  const shortlisted = useSearchStore((s) => s.shortlist.length);
  return (
    <div className="flex h-screen flex-col">
      <div className="flex min-h-0 flex-1">
        <aside className="flex w-rail flex-none flex-col border-r border-rule bg-oxide-900 lg:w-shelf">
          <div className="flex h-14 items-center justify-center border-b border-rule lg:justify-start lg:px-4">
            <span className="lg:hidden">
              <Wordmark showText={false} />
            </span>
            <span className="hidden lg:block">
              <Wordmark />
            </span>
          </div>
          <nav aria-label="Main" className="grid gap-0.5 p-2">
            <NavItem view="workspace" current={current} icon={<Search aria-hidden size={16} strokeWidth={1.75} />} label="Search" />
            <NavItem view="shortlist" current={current} icon={<Star aria-hidden size={16} strokeWidth={1.75} />} label={`Shortlist (${shortlisted})`} />
          </nav>
          <LibrarySection />
          <ScanPanel />
          <LibraryRail />
          <nav aria-label="Settings" className="grid border-t border-rule p-2">
            <NavItem view="settings" current={current} icon={<SettingsIcon aria-hidden size={16} strokeWidth={1.75} />} label="Settings" />
          </nav>
        </aside>
        <main className="flex min-h-0 min-w-0 flex-1 flex-col">{children}</main>
      </div>
      <PlayerBar />
    </div>
  );
}

/** Under the search head: a model is missing or being checked / downloaded. Null while the model is ready. */
export function ModelBanner() {
  const overview = useAppStore((s) => s.overview);
  const running = useAppStore((s) => s.running);
  const progress = useAppStore((s) => s.progress);
  const download = useAppStore((s) => s.download);
  const goto = useAppStore((s) => s.goto);
  const model = defaultModel(overview);
  if (!model || model.state === "ready") return null;

  if (running?.modelId === model.id) {
    const pct = progress ? percent(progress.overall_done, progress.overall_total) : 0;
    return (
      <button
        type="button"
        onClick={() => goto("setup")}
        className="flex min-h-10 w-full cursor-pointer items-center gap-2.5 border-b border-rule bg-oxide-900 px-5 text-left text-meta text-bone-300"
      >
        <LoaderCircle aria-hidden size={16} strokeWidth={1.75} className="animate-spin text-leader-amber" />
        <span>
          {running.kind === "import" ? "Importing" : "Downloading"} <b className="font-medium text-bone-100">{model.display_name}</b>
          {progress ? ` — ${pct}%` : ""}. Search and scanning are off until then.
        </span>
        <span className="grow" />
        <ChevronRight aria-hidden size={16} strokeWidth={1.75} className="text-bone-500" />
      </button>
    );
  }

  if (model.state === "verifying") {
    return (
      <div className="flex min-h-10 items-center gap-2.5 border-b border-rule bg-oxide-900 px-5 text-meta text-bone-300">
        <LoaderCircle aria-hidden size={16} strokeWidth={1.75} className="animate-spin text-leader-amber" />
        <span>
          Checking <b className="font-medium text-bone-100">{model.display_name}</b>… Search and scanning are off until then.
        </span>
      </div>
    );
  }

  const size = model.bytes_to_download > 0 ? ` (${formatApproxMb(model.bytes_to_download)})` : "";
  return (
    <button
      type="button"
      onClick={() => {
        // Only this banner takes the user to Setup: it is where the download is shown. Elsewhere it stays put.
        goto("setup");
        void download(model.id);
      }}
      className="flex min-h-10 w-full cursor-pointer items-center gap-2.5 border-b border-rule bg-oxide-900 px-5 text-left text-meta text-bone-300 hover:bg-oxide-850"
    >
      <CircleAlert aria-hidden size={16} strokeWidth={1.75} className="text-leader-red" />
      <span>
        Missing <b className="font-medium text-bone-100">{model.display_name}</b> — click here to download{size}. Search and scanning
        are off until then; your shortlist and playback still work.
      </span>
      <span className="grow" />
      <ChevronRight aria-hidden size={16} strokeWidth={1.75} className="text-bone-500" />
    </button>
  );
}

/** The workspace: the banners and the search pane (VC-17); the library sidebar lives in `Shell` (VC-16). */
export function Workspace() {
  return (
    <Shell current="workspace">
      <ModelBanner />
      <EngineBanner />
      <DeviceNotice />
      <UpdateBanner />
      <IndexingBanner />
      <SearchPane />
    </Shell>
  );
}
