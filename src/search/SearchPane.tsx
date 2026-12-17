import { useEffect, useRef } from "react";
import type { ReactNode } from "react";
import { ChevronDown, LoaderCircle, Search, Tag, X } from "lucide-react";
import { events } from "../bindings";
import type { KindFilterDto } from "../bindings";
import { PRESETS, DURATIONS, useSearchStore } from "../search-store";
import type { DurationId } from "../search-store";
import { defaultModel, useAppStore } from "../store";
import { ResultsTable } from "./ResultsTable";

const KINDS: { id: KindFilterDto; label: string }[] = [
  { id: "all", label: "All" },
  { id: "music", label: "Music" },
  { id: "sfx", label: "SFX" },
];

function Segmented() {
  const kind = useSearchStore((s) => s.kind);
  const setKind = useSearchStore((s) => s.setKind);
  const group = useRef<HTMLDivElement>(null);
  // A radio group is one tab stop; the arrows choose (and move focus with the choice).
  const onKeyDown = (e: React.KeyboardEvent) => {
    const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (step === 0) return;
    e.preventDefault();
    const at = KINDS.findIndex((k) => k.id === kind);
    const next = KINDS[(at + step + KINDS.length) % KINDS.length];
    if (!next) return;
    setKind(next.id);
    group.current?.querySelectorAll<HTMLButtonElement>("[role=radio]")[KINDS.indexOf(next)]?.focus();
  };
  return (
    <div ref={group} role="radiogroup" aria-label="Kind" onKeyDown={onKeyDown} className="flex h-7 items-center gap-0.5 rounded-sm border border-bone-700 p-0.5">
      {KINDS.map((k) => (
        <button
          key={k.id}
          type="button"
          role="radio"
          tabIndex={kind === k.id ? 0 : -1}
          aria-checked={kind === k.id}
          onClick={() => setKind(k.id)}
          className={`h-full cursor-pointer rounded-xs px-3 text-meta font-medium ${
            kind === k.id ? "bg-oxide-800 text-bone-100 shadow-[inset_0_0_0_1px_var(--color-rule-strong)]" : "text-bone-300 hover:text-bone-100"
          }`}
        >
          {k.label}
        </button>
      ))}
    </div>
  );
}

/** A filter button: caption + current value over a native select (keyboard and screen readers for free). */
function FilterSelect({
  label,
  value,
  shown,
  onChange,
  children,
  className = "",
}: {
  label: string;
  value: string;
  shown: string;
  onChange: (value: string) => void;
  children: ReactNode;
  className?: string;
}) {
  return (
    <label
      className={`relative h-7 cursor-pointer items-center gap-1.5 rounded-sm border border-rule-strong px-2.5 text-meta text-bone-300 focus-within:border-bone-300 focus-within:ring-1 focus-within:ring-bone-300 hover:border-bone-500 ${className || "flex"}`}
    >
      <span>{label}</span>
      <b className="max-w-[16ch] truncate font-medium text-bone-100">{shown}</b>
      <ChevronDown aria-hidden size={14} strokeWidth={1.75} className="text-bone-500" />
      <select
        aria-label={label}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="absolute inset-0 size-full cursor-pointer opacity-0 [&>option]:bg-oxide-800 [&>option]:text-bone-100"
      >
        {children}
      </select>
    </label>
  );
}

function Filters() {
  const duration = useSearchStore((s) => s.duration);
  const pack = useSearchStore((s) => s.pack);
  const rootId = useSearchStore((s) => s.rootId);
  const packs = useSearchStore((s) => s.packs);
  const roots = useSearchStore((s) => s.roots);
  const setDuration = useSearchStore((s) => s.setDuration);
  const setPack = useSearchStore((s) => s.setPack);
  const setRoot = useSearchStore((s) => s.setRoot);
  const root = roots.find((r) => r.id === rootId);
  return (
    <>
      <FilterSelect label="Duration" value={duration} shown={DURATIONS.find((d) => d.id === duration)?.label ?? "Any"} onChange={(v) => setDuration(v as DurationId)}>
        {DURATIONS.map((d) => (
          <option key={d.id} value={d.id}>
            {d.label}
          </option>
        ))}
      </FilterSelect>
      <FilterSelect label="Pack" value={pack ?? ""} shown={pack ?? "All packs"} onChange={(v) => setPack(v === "" ? null : v)} className="hidden lg:flex">
        <option value="">All packs</option>
        {packs.map((p) => (
          <option key={p.pack} value={p.pack}>
            {p.pack}
          </option>
        ))}
      </FilterSelect>
      <FilterSelect
        label="Folder"
        value={rootId === null ? "" : String(rootId)}
        shown={root ? root.display_path : "All"}
        onChange={(v) => setRoot(v === "" ? null : Number(v))}
        className="hidden lg:flex"
      >
        <option value="">All</option>
        {roots.map((r) => (
          <option key={r.id} value={r.id}>
            {r.display_path}
          </option>
        ))}
      </FilterSelect>
    </>
  );
}

function OnlineSwitch() {
  const on = useSearchStore((s) => s.onlineOnly);
  const set = useSearchStore((s) => s.setOnlineOnly);
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      onClick={() => set(!on)}
      className="flex h-7 cursor-pointer items-center gap-2 text-body text-bone-300 hover:text-bone-100"
    >
      <span
        aria-hidden
        className={`relative h-4 w-7 flex-none rounded-full border transition-colors duration-quick ${on ? "border-bone-100 bg-bone-100" : "border-bone-700 bg-oxide-800"}`}
      >
        <i className={`absolute top-px size-3 rounded-full transition-all duration-quick ${on ? "left-[13px] bg-oxide-950" : "left-px bg-bone-500"}`} />
      </span>
      Online only
    </button>
  );
}

function Summary() {
  const response = useSearchStore((s) => s.response);
  const loading = useSearchStore((s) => s.loading);
  const mode = useSearchStore((s) => s.mode);
  const clearSimilar = useSearchStore((s) => s.clearSimilar);
  const offline = response?.rows.filter((r) => !r.online).length ?? 0;
  return (
    <div className="flex min-w-0 items-center gap-2 whitespace-nowrap text-meta text-bone-500" aria-live="polite">
      {mode.type === "similar" && (
        <span className="flex max-w-[28ch] items-center gap-1 truncate text-bone-300">
          Similar to <b className="truncate font-medium text-bone-100">{mode.name}</b>
          <button
            type="button"
            aria-label="Clear similar search"
            onClick={clearSimilar}
            className="grid size-5 flex-none cursor-pointer place-content-center rounded-sm text-bone-500 hover:bg-oxide-850 hover:text-bone-100"
          >
            <X aria-hidden size={12} strokeWidth={1.75} />
          </button>
        </span>
      )}
      {loading && <LoaderCircle aria-label="Searching" size={14} strokeWidth={1.75} className="animate-spin text-leader-amber" />}
      {response && (
        <span>
          <b className="font-medium text-bone-100">{response.rows.length}</b> {response.rows.length === 1 ? "result" : "results"}
          {offline > 0 && ` · ${offline} on offline drives`}
        </span>
      )}
    </div>
  );
}

const OFF_TITLE = {
  model: "Search is off until the model is downloaded",
  loading: "Search turns on once the engine has loaded",
  failed: "Search is off: the search engine could not start",
} as const;

function SearchField({ ready, why }: { ready: boolean; why?: keyof typeof OFF_TITLE | null }) {
  const query = useSearchStore((s) => s.query);
  const setQuery = useSearchStore((s) => s.setQuery);
  const submit = useSearchStore((s) => s.submit);
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        input.current?.focus();
        input.current?.select();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <div
      className={`flex h-10 items-center gap-2.5 rounded-sm border bg-oxide-850 pl-3 pr-2 text-title font-medium focus-within:border-bone-300 focus-within:ring-1 focus-within:ring-bone-300 ${ready ? "border-bone-700" : "border-rule-strong"}`}
      title={ready || !why ? undefined : OFF_TITLE[why]}
    >
      <Search aria-hidden size={16} strokeWidth={1.75} className="flex-none text-bone-500" />
      <input
        ref={input}
        aria-label="Search"
        value={query}
        disabled={!ready}
        placeholder="Describe a sound or a mood…"
        onChange={(e) => setQuery(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") submit();
        }}
        className="min-w-0 grow bg-transparent text-bone-100 outline-none placeholder:text-bone-500 disabled:cursor-not-allowed disabled:text-bone-700"
      />
      {query !== "" && ready && (
        <button
          type="button"
          aria-label="Clear search"
          onClick={() => {
            setQuery("");
            input.current?.focus();
          }}
          className="grid size-7 flex-none cursor-pointer place-content-center rounded-sm text-bone-500 hover:bg-oxide-800 hover:text-bone-100"
        >
          <X aria-hidden size={16} strokeWidth={1.75} />
        </button>
      )}
      <kbd className="hidden flex-none rounded-xs border-2 border-rule px-1.5 text-caption font-semibold uppercase tracking-caption text-bone-500 font-stretch-condensed lg:block">
        Ctrl K
      </kbd>
    </div>
  );
}

function Chips({ ready }: { ready: boolean }) {
  const query = useSearchStore((s) => s.query);
  const submit = useSearchStore((s) => s.submit);
  const tagText = useSearchStore((s) => s.tagText);
  const setTagText = useSearchStore((s) => s.setTagText);
  return (
    <div className="flex min-h-11 items-center gap-2 overflow-hidden border-b border-rule px-5 pb-3 pt-0.5">
      <div role="group" aria-label="Example searches" className="flex min-w-0 items-center gap-2">
        {PRESETS.map((text, i) => {
          const selected = query.trim().toLowerCase() === text.toLowerCase();
          return (
            <button
              key={text}
              type="button"
              disabled={!ready}
              aria-pressed={selected}
              onClick={() => submit(text)}
              className={`h-[26px] flex-none cursor-pointer whitespace-nowrap rounded-xs border px-2.5 text-meta disabled:cursor-not-allowed disabled:border-rule disabled:text-bone-700 ${
                i >= 3 ? "hidden lg:inline-flex lg:items-center" : "inline-flex items-center"
              } ${
                selected
                  ? "border-bone-100 bg-bone-100 font-medium text-oxide-950"
                  : "border-rule-strong text-bone-300 hover:enabled:border-bone-500 hover:enabled:text-bone-100"
              }`}
            >
              {text}
            </button>
          );
        })}
      </div>
      <span className="grow" />
      <label className="flex h-[26px] w-44 flex-none items-center gap-1.5 rounded-xs border border-rule-strong px-2 text-meta text-bone-300 focus-within:border-bone-300 focus-within:ring-1 focus-within:ring-bone-300">
        <Tag aria-hidden size={13} strokeWidth={1.75} className="flex-none text-bone-500" />
        <input
          aria-label="Tag text"
          value={tagText}
          disabled={!ready}
          placeholder="Artist, title, album…"
          onChange={(e) => setTagText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") useSearchStore.getState().submit();
          }}
          className="min-w-0 grow bg-transparent text-bone-100 outline-none placeholder:text-bone-500 disabled:cursor-not-allowed"
        />
      </label>
    </div>
  );
}

/** The search band, filter toolbar and results of the workspace. Renders store state and sends intents. */
export function SearchPane() {
  const overview = useAppStore((s) => s.overview);
  const phase = useAppStore((s) => s.engine?.phase);
  const modelReady = defaultModel(overview)?.state === "ready";
  // While the engine loads or has failed a search could only fail: the banner above says why.
  const off: "model" | "loading" | "failed" | null = !modelReady ? "model" : phase === "loading" ? "loading" : phase === "failed" ? "failed" : null;
  const ready = off === null;
  const refreshLists = useSearchStore((s) => s.refreshLists);
  const libraryChanged = useSearchStore((s) => s.libraryChanged);

  useEffect(() => {
    void refreshLists();
    const unlisten = events.libraryChanged.listen((e) => libraryChanged(e.payload.reason));
    return () => {
      void unlisten.then((u) => u());
    };
  }, [refreshLists, libraryChanged]);

  return (
    <>
      <div className="px-5 pb-3 pt-3">
        <SearchField ready={ready} why={off} />
      </div>
      <Chips ready={ready} />
      <div className="flex min-h-11 flex-wrap items-center gap-x-2 gap-y-1 border-b border-rule px-5 py-2">
        <Segmented />
        <Filters />
        <span className="grow" />
        <Summary />
        <span aria-hidden className="mx-1 h-5 w-px bg-rule" />
        <OnlineSwitch />
      </div>
      <ResultsTable off={off} />
    </>
  );
}
