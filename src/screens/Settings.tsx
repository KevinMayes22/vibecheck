import { useState } from "react";
import type { ReactNode } from "react";
import { CircleAlert, CircleCheck, CircleStop, FileText, FolderOpen, KeyRound, Upload } from "lucide-react";
import type { DeviceSetting } from "../bindings";
import { Button } from "../components/Button";
import { DEVICE_LABELS } from "../components/DeviceBadge";
import { ModelTable, OverallProgress } from "../components/ModelTable";
import { formatBytes } from "../format";
import { useAppStore } from "../store";
import { CAPTION, FIELD } from "../ui";
import { Shell } from "./Shell";
import { UpdateBanner } from "./UpdateBanner";

function Section({ caption, children }: { caption: string; children: ReactNode }) {
  return (
    <section className="grid grid-cols-[180px_minmax(0,1fr)] gap-x-6 gap-y-4 border-b border-rule py-5">
      <h2 className={`${CAPTION} m-0 pt-1.5`}>{caption}</h2>
      <div className="grid min-w-0 gap-1.5">{children}</div>
    </section>
  );
}

const HELP = "max-w-[62ch] text-meta text-bone-500";

function DeviceSection() {
  const device = useAppStore((s) => s.device);
  const engine = useAppStore((s) => s.engine);
  const setDevice = useAppStore((s) => s.setDevice);
  if (!device) return null;
  const active = device.active;
  return (
    <Section caption="Inference">
      <label htmlFor="device" className="font-medium">
        Device
      </label>
      <select
        id="device"
        value={device.preference}
        onChange={(e) => void setDevice(e.target.value as DeviceSetting)}
        className={`${FIELD} min-w-[260px] justify-self-start`}
      >
        {(Object.keys(DEVICE_LABELS) as DeviceSetting[]).map((d) => (
          <option key={d} value={d}>
            {DEVICE_LABELS[d]}
          </option>
        ))}
      </select>
      {active ? (
        <span className="inline-flex items-center gap-1.5 text-meta font-medium text-leader-green" data-testid="active-device">
          <CircleCheck aria-hidden size={14} strokeWidth={1.75} />
          Active: {active.label}
        </span>
      ) : (
        <span className="text-meta text-bone-500" title={device.available.join(" | ")}>
          Not loaded yet
        </span>
      )}
      {active?.fallback_reason && (
        <span className="inline-flex items-start gap-1.5 text-meta text-leader-amber">
          <CircleAlert aria-hidden size={14} strokeWidth={1.75} className="mt-0.5" />
          Fell back to the CPU: {active.fallback_reason}
        </span>
      )}
      {engine?.phase === "failed" && engine.message && <span className="text-meta text-leader-red">{engine.message}</span>}
      <span className={HELP}>
        Automatic uses DirectML and falls back to CPU if the GPU can’t start. Choose CPU to free the GPU for your editor.
      </span>
    </Section>
  );
}

function SearchSection() {
  const settings = useAppStore((s) => s.settings);
  const saveSettings = useAppStore((s) => s.saveSettings);
  const [draft, setDraft] = useState<string | null>(null);
  if (!settings) return null;
  const template = draft ?? settings.query_template;
  const commit = () => {
    if (draft !== null && draft !== settings.query_template) void saveSettings({ ...settings, query_template: draft });
    setDraft(null);
  };
  return (
    <Section caption="Search">
      <label className="flex items-center gap-2 font-medium">
        <input
          type="checkbox"
          checked={settings.caption_template}
          onChange={(e) => void saveSettings({ ...settings, caption_template: e.target.checked })}
        />
        Caption template
      </label>
      <label htmlFor="query-template" className="text-meta text-bone-500">
        Template
      </label>
      <input
        id="query-template"
        type="text"
        spellCheck={false}
        disabled={!settings.caption_template}
        value={template}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => e.key === "Enter" && commit()}
        className={`${FIELD} w-full max-w-[460px] bg-transparent disabled:text-bone-700`}
      />
      <span className={HELP}>
        Off: your query is searched exactly as typed. On: it goes into the template at {"{query}"} first, which can help
        short or abstract queries but pulls results toward the same few tracks. A template without {"{query}"} is reset.
      </span>
    </Section>
  );
}

function LibrarySection() {
  const settings = useAppStore((s) => s.settings);
  const saveSettings = useAppStore((s) => s.saveSettings);
  if (!settings) return null;
  return (
    <Section caption="Library">
      <label className="flex items-center gap-2 font-medium">
        <input
          type="checkbox"
          checked={settings.auto_rescan}
          onChange={(e) => void saveSettings({ ...settings, auto_rescan: e.target.checked })}
        />
        Auto-rescan on start and drive connect
      </label>
      <span className={HELP}>
        Scans your folders when VibeCheck starts and when a drive is plugged back in, so new files appear without a
        manual re-scan. Scans are quick when nothing changed. Re-scan from the Library page works either way.
      </span>
    </Section>
  );
}

function ModelsSection() {
  const overview = useAppStore((s) => s.overview);
  const running = useAppStore((s) => s.running);
  const progress = useAppStore((s) => s.progress);
  const access = useAppStore((s) => s.access);
  const { download, cancel, importFiles, openModelsFolder, openModelPage } = useAppStore.getState();
  if (!overview) return null;
  const busy = running !== null;
  return (
    <Section caption="Models">
      {overview.models.map((model) => {
        const here = running?.modelId === model.id;
        const downloading = here && running.kind === "download";
        const needsAccess = access?.modelId === model.id;
        return (
          <div key={model.id} className="grid gap-2">
            {overview.models.length > 1 && <b className="font-medium">{model.display_name}</b>}
            {downloading && progress && <OverallProgress progress={progress} />}
            <ModelTable
              model={model}
              progress={here ? progress : null}
              busy={busy}
              needsAccess={needsAccess}
              compact
              onRedownload={() => void download(model.id)}
            />
            {needsAccess && access && (
              <div className="flex items-center gap-2 text-meta text-bone-300">
                <span>
                  {access.tokenSent ? "Hugging Face rejected your token." : "Hugging Face needs you to accept this model’s terms."}
                </span>
                <Button variant="ghost" onClick={() => void openModelPage(model.id)}>
                  Open model page
                </Button>
                <span className="text-bone-500">Then save a token below and retry.</span>
              </div>
            )}
            <div className="flex items-center gap-2">
              <span className="truncate text-meta text-bone-500" title={overview.models_dir}>
                {overview.models_dir} · {formatBytes(model.total_size)}
              </span>
              <span className="grow" />
              <Button variant="ghost" onClick={() => void openModelsFolder()}>
                <FolderOpen aria-hidden size={14} strokeWidth={1.75} />
                Open folder
              </Button>
              {downloading ? (
                <Button onClick={() => void cancel(model.id)}>
                  <CircleStop aria-hidden size={14} strokeWidth={1.75} />
                  Cancel
                </Button>
              ) : (
                <>
                  {model.state !== "ready" && model.bytes_to_download > 0 && (
                    <Button variant="primary" disabled={busy} onClick={() => void download(model.id)}>
                      Download missing
                    </Button>
                  )}
                  <Button disabled={busy} onClick={() => void importFiles(model.id)}>
                    <Upload aria-hidden size={14} strokeWidth={1.75} />
                    Import from file…
                  </Button>
                </>
              )}
            </div>
          </div>
        );
      })}
    </Section>
  );
}

function TokenSection() {
  const tokenSet = useAppStore((s) => s.overview?.token_set ?? false);
  const access = useAppStore((s) => s.access);
  const { saveToken, clearToken, saveTokenAndRetry } = useAppStore.getState();
  const [token, setToken] = useState("");
  const submit = () => {
    const value = token.trim();
    if (!value) return;
    setToken("");
    // A refused download is waiting: save and retry it, otherwise just store the token.
    void (access ? saveTokenAndRetry(access.modelId, value) : saveToken(value));
  };
  return (
    <Section caption="Hugging Face">
      <label htmlFor="settings-token" className="font-medium">
        Access token <span className="font-normal text-bone-500">(optional)</span>
      </label>
      <form
        className="flex items-center gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <div className={`${FIELD} max-w-[340px] grow`}>
          <KeyRound aria-hidden size={14} strokeWidth={1.75} className="text-bone-500" />
          <input
            id="settings-token"
            type="password"
            autoComplete="off"
            spellCheck={false}
            value={token}
            onChange={(e) => setToken(e.target.value)}
            placeholder={tokenSet ? "Saved — enter a new token to replace it" : "Not set"}
            className="min-w-0 grow bg-transparent tabular-nums outline-none placeholder:text-bone-500 focus-visible:outline-none"
          />
        </div>
        <Button type="submit" disabled={token.trim() === ""}>
          {access ? "Save and retry" : "Save token"}
        </Button>
        {tokenSet && (
          <Button variant="danger" onClick={() => void clearToken()}>
            Clear token
          </Button>
        )}
      </form>
      {tokenSet && (
        <span className="inline-flex items-center gap-1.5 text-meta font-medium text-leader-green">
          <CircleCheck aria-hidden size={14} strokeWidth={1.75} />
          Token saved
        </span>
      )}
      <span className={HELP}>
        Only needed for models that require accepting terms. Stored in Windows Credential Manager and sent only to huggingface.co.
      </span>
    </Section>
  );
}

function AboutSection() {
  const openNotices = useAppStore((s) => s.openNotices);
  const openLogsFolder = useAppStore((s) => s.openLogsFolder);
  return (
    <Section caption="About">
      <span className="font-medium">VibeCheck {__APP_VERSION__}</span>
      <div className="flex flex-wrap gap-2">
        <Button variant="ghost" onClick={() => void openNotices()}>
          <FileText aria-hidden size={14} strokeWidth={1.75} />
          Third-party notices
        </Button>
        <Button variant="ghost" onClick={() => void openLogsFolder()}>
          <FolderOpen aria-hidden size={14} strokeWidth={1.75} />
          Open logs folder
        </Button>
      </div>
      <span className={HELP}>
        Licences of the open-source components and Microsoft runtimes VibeCheck ships with. The logs folder holds the
        diagnostic log; attach it when reporting a problem. It never contains your audio or your token.
      </span>
    </Section>
  );
}

export function Settings() {
  const error = useAppStore((s) => s.error);
  return (
    <Shell current="settings">
      <div className="flex h-14 flex-none items-center border-b border-rule px-8">
        <h1 className="m-0 text-heading font-semibold">Settings</h1>
      </div>
      <UpdateBanner />
      <div className="min-h-0 flex-1 overflow-y-auto px-8 pb-8">
        <div className="max-w-[760px]">
          {error && (
            <p role="alert" className="mb-0 mt-4 flex items-start gap-2 text-leader-red">
              <CircleAlert aria-hidden size={16} strokeWidth={1.75} className="mt-0.5" />
              <span>{error}</span>
            </p>
          )}
          <DeviceSection />
          <SearchSection />
          <LibrarySection />
          <ModelsSection />
          <TokenSection />
          <AboutSection />
        </div>
      </div>
    </Shell>
  );
}
