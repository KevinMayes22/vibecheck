import { AudioWaveform } from "lucide-react";
import { useAppStore } from "./store";

export function App() {
  const ready = useAppStore((s) => s.ready);
  return (
    <main className="flex h-screen flex-col items-center justify-center gap-3">
      <AudioWaveform aria-hidden className="h-10 w-10 text-violet-400" />
      <h1 className="text-2xl font-semibold">VibeCheck</h1>
      <p className="text-sm text-neutral-400">{ready ? "Ready" : "Loading"}</p>
    </main>
  );
}
