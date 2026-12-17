import { useEffect } from "react";
import { LoaderCircle } from "lucide-react";
import { Toaster } from "./components/Toaster";
import { LibraryPrompts } from "./library/Prompts";
import { ScanErrorsDrawer } from "./library/ScanErrorsDrawer";
import { useLibraryStore } from "./library-store";
import { connectPlayer } from "./player-store";
import { useSearchStore } from "./search-store";
import { useAppStore } from "./store";
import { Settings } from "./screens/Settings";
import { Setup } from "./screens/Setup";
import { Shortlist } from "./screens/Shortlist";
import { Workspace } from "./screens/Shell";

/** Picks the screen from the store's `view`; the store mirrors the backend and decides the first one. */
export function App() {
  const view = useAppStore((s) => s.view);
  const connect = useAppStore((s) => s.connect);
  const connectLibrary = useLibraryStore((s) => s.connect);

  useEffect(() => {
    const done = connect();
    const libraryDone = connectLibrary();
    return () => {
      void done.then((unlisten) => unlisten());
      void libraryDone.then((unlisten) => unlisten());
    };
  }, [connect, connectLibrary]);

  // Row intents, "Preparing pack…" progress and the player's keys live as long as the app does.
  useEffect(() => connectPlayer(), []);

  // The sidebar's "Shortlist (N)" needs the count before the shortlist view is opened, but Setup has no sidebar (and
  // nothing to list before a library exists): load it when the app enters the workspace.
  const refreshShortlist = useSearchStore((s) => s.refreshShortlist);
  const inWorkspace = view !== null && view !== "setup";
  useEffect(() => {
    if (inWorkspace) void refreshShortlist();
  }, [inWorkspace, refreshShortlist]);

  return (
    <>
      {screen(view)}
      <ScanErrorsDrawer />
      <LibraryPrompts />
      <Toaster />
    </>
  );
}

function screen(view: ReturnType<typeof useAppStore.getState>["view"]) {
  switch (view) {
    case "setup":
      return <Setup />;
    case "settings":
      return <Settings />;
    case "workspace":
      return <Workspace />;
    case "shortlist":
      return <Shortlist />;
    default:
      return (
        <main role="status" className="grid h-screen place-content-center justify-items-center gap-2 text-bone-500">
          <LoaderCircle aria-hidden size={20} strokeWidth={1.75} className="animate-spin text-leader-amber" />
          Loading…
        </main>
      );
  }
}
