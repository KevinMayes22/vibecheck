import { useEffect } from "react";
import { AudioWaveform } from "lucide-react";
import { useAppStore } from "./store";

/** Placeholder until the Setup screen (VC-15): shows what the backend reports, so a running app is visibly alive. */
export function App() {
  const overview = useAppStore((s) => s.overview);
  const engine = useAppStore((s) => s.engine);
  const error = useAppStore((s) => s.error);
  const connect = useAppStore((s) => s.connect);

  useEffect(() => {
    const done = connect();
    return () => {
      void done.then((unlisten) => unlisten());
    };
  }, [connect]);

  const model = overview?.models.find((m) => m.id === overview.default_model_id);
  return (
    <main className="flex h-screen flex-col items-center justify-center gap-3">
      <AudioWaveform aria-hidden className="h-10 w-10 text-violet-400" />
      <h1 className="text-2xl font-semibold">VibeCheck</h1>
      {error && <p className="text-sm text-red-400">{error}</p>}
      {model ? (
        <p className="text-sm text-neutral-400" data-testid="model-status">
          {model.display_name}: <span className="font-medium text-neutral-200">{model.state}</span>
        </p>
      ) : (
        !error && <p className="text-sm text-neutral-400">Loading</p>
      )}
      {engine && (
        <p className="text-xs text-neutral-500" data-testid="engine-state">
          Search engine: {engine.phase}
          {engine.stage ? ` (${engine.stage})` : ""}
        </p>
      )}
    </main>
  );
}
