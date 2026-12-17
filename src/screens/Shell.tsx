import type { ReactNode } from "react";
import { ChevronRight, CircleAlert, LoaderCircle, Search, Settings as SettingsIcon } from "lucide-react";
import { Wordmark } from "../components/Wordmark";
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
  return (
    <div className="flex h-screen">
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
        </nav>
        <nav aria-label="Settings" className="mt-auto grid border-t border-rule p-2">
          <NavItem view="settings" current={current} icon={<SettingsIcon aria-hidden size={16} strokeWidth={1.75} />} label="Settings" />
        </nav>
      </aside>
      <main className="flex min-w-0 flex-1 flex-col">{children}</main>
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
      onClick={() => void download(model.id)}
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

/** Placeholder until VC-16 (library) and VC-17 (search): the banner and a disabled search field that explains why. */
export function Workspace() {
  const overview = useAppStore((s) => s.overview);
  const model = defaultModel(overview);
  const ready = model?.state === "ready";
  return (
    <Shell current="workspace">
      <ModelBanner />
      <div className="border-b border-rule px-5 pb-3 pt-3">
        <div
          className="flex h-10 items-center gap-2.5 rounded-sm border border-bone-700 bg-oxide-850 px-3 text-title font-medium"
          title={ready ? "Search arrives with the search ticket" : "Search is off until the model is downloaded"}
        >
          <Search aria-hidden size={16} strokeWidth={1.75} className="text-bone-500" />
          <input
            aria-label="Search"
            disabled
            placeholder="Describe a sound…"
            className="min-w-0 grow cursor-not-allowed bg-transparent text-bone-700 outline-none placeholder:text-bone-700"
          />
        </div>
      </div>
      <div className="grid flex-1 place-content-center justify-items-center gap-2 text-center text-bone-500">
        <h1 className="m-0 text-title font-semibold text-bone-100">Workspace</h1>
        <span className="max-w-[44ch]">Library and search arrive in the next tickets.</span>
      </div>
    </Shell>
  );
}
