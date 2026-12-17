import { useMemo } from "react";
import { Button } from "../components/Button";
import { Dialog } from "../components/Dialog";
import { currentPrompt, useLibraryStore } from "../library-store";

/** The question the library needs answered, if any: look-alike drive, missing folder, remove a folder. */
export function LibraryPrompts() {
  const own = useLibraryStore((s) => s.prompt);
  const roots = useLibraryStore((s) => s.roots);
  const queue = useLibraryStore((s) => s.queue);
  const dismissed = useLibraryStore((s) => s.dismissed);
  // Derived here, not in a selector: a selector returning a fresh object every time would re-render forever.
  const prompt = useMemo(() => currentPrompt({ prompt: own, roots, queue, dismissed }), [own, roots, queue, dismissed]);
  const { closePrompt, confirmRebind, newVolume, confirmMissing, keepMissing, removeRoot } = useLibraryStore.getState();
  if (!prompt) return null;
  const name = (id: number) => roots.find((r) => r.id === id)?.name ?? "this folder";

  if (prompt.kind === "rebind") {
    const { label, base_path } = prompt.rebind;
    return (
      <Dialog
        title="Is this the same disk?"
        onClose={closePrompt}
        actions={
          <>
            <Button onClick={() => void newVolume()}>{prompt.addPath !== null ? "No, a different disk" : "Not now"}</Button>
            <Button variant="primary" onClick={() => void confirmRebind()}>
              Yes, same disk
            </Button>
          </>
        }
      >
        <p className="m-0">
          Is <b className="font-medium text-bone-100">{label}</b> at <b className="font-medium text-bone-100">{base_path}</b> the same disk as before?
        </p>
        <p className="m-0 text-meta text-bone-500">
          Yes keeps its tracks, stars and folders. Until you confirm, its files can be read but nothing is ever removed from your library.
        </p>
      </Dialog>
    );
  }

  if (prompt.kind === "missing") {
    return (
      <Dialog
        title="Folder is missing"
        onClose={closePrompt}
        actions={
          <>
            <Button variant="danger" onClick={() => void confirmMissing(prompt.rootId)}>
              Remove from library
            </Button>
            <Button variant="primary" onClick={() => void keepMissing(prompt.rootId)}>
              Keep it
            </Button>
          </>
        }
      >
        <p className="m-0">
          <b className="font-medium text-bone-100">{prompt.path}</b> is gone from a connected drive.
        </p>
        <p className="m-0 text-meta text-bone-500">
          Remove it to drop its tracks from the index, or keep it in case the folder comes back. Your files are never touched.
        </p>
      </Dialog>
    );
  }

  return (
    <Dialog
      title={`Remove ${name(prompt.rootId)}?`}
      onClose={closePrompt}
      actions={
        <>
          <Button data-initial-focus onClick={closePrompt}>
            Cancel
          </Button>
          <Button variant="danger" onClick={() => void removeRoot(prompt.rootId)}>
            Remove
          </Button>
        </>
      }
    >
      <p className="m-0">Its tracks leave the search index and any scan of it stops. Nothing on disk is changed or deleted.</p>
    </Dialog>
  );
}
