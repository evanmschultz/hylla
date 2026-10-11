import { dropPointToCss, NO_PATH_DROP } from "@/lib/dropPoint";
import { keptDrop } from "@/lib/fileDrop";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useEffect } from "react";
import { useTerminalDropStore } from "./dropStore";
import { formatDroppedPaths } from "./quoteShellPath";
import { pasteIntoLeaf } from "./rendererPool";
import {
  clearDropFailure,
  reasonOf,
  reportDropFailure,
} from "./terminalClipboard";
import { leafCwd } from "./useTerminalSession";

/** Said for a file dropped on a terminal whose shell is on another computer. */
export const REMOTE_DROP =
  "This terminal runs on another computer. It cannot open a file dropped here, so nothing was typed.";

type Leaf = { id: number; remote: boolean };

function leafAt(position: { x: number; y: number }): Leaf | null {
  const { x, y } = dropPointToCss(position);
  const el = document.elementFromPoint(x, y);
  const leafEl = el?.closest<HTMLElement>("[data-pane-leaf]");
  if (!leafEl) return null;
  const id = Number(leafEl.dataset.paneLeaf);
  if (!Number.isFinite(id)) return null;
  return { id, remote: leafEl.dataset.paneRemote !== undefined };
}

async function dropOnLeaf(leaf: Leaf, tauriPaths: string[]) {
  // WHY nothing is asked or typed: a path on this device names nothing on the
  // shell's computer, and the app's kept copy is on this device too.
  if (leaf.remote) {
    reportDropFailure(tauriPaths.length ? REMOTE_DROP : NO_PATH_DROP);
    return;
  }
  const { paths, problems } = await keptDrop(tauriPaths, leafCwd(leaf.id));
  if (!paths.length) {
    reportDropFailure(problems.join(" ") || NO_PATH_DROP);
    return;
  }
  const pasted = pasteIntoLeaf(leaf.id, formatDroppedPaths(paths));
  if (!pasted.reached) {
    reportDropFailure(
      `The terminal is not taking input right now: ${pasted.reason}.`,
    );
  } else if (problems.length) {
    reportDropFailure(problems.join(" "));
  } else {
    clearDropFailure();
  }
}

/** Wires native OS file drops into the terminal pane under the cursor: shows a
 * drop overlay on that pane while dragging, and bracketed-pastes the
 * shell-quoted path(s) on drop, a file macOS removes after the drag typed as
 * the copy the app kept. Drops outside any terminal leaf are left to what is
 * there; a drop that cannot be typed, with an item that could not be kept, or
 * on a terminal whose shell is on another computer, is shown, never dropped
 * silently. */
export function useTerminalFileDrop(): void {
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    const setTarget = useTerminalDropStore.getState().setTarget;

    void getCurrentWebview()
      .onDragDropEvent((e) => {
        const p = e.payload;
        if (p.type === "enter" || p.type === "over") {
          setTarget(leafAt(p.position)?.id ?? null);
          return;
        }
        if (p.type === "leave") {
          setTarget(null);
          return;
        }
        if (p.type === "drop") {
          setTarget(null);
          const leaf = leafAt(p.position);
          if (leaf !== null) void dropOnLeaf(leaf, p.paths);
        }
      })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch((err) =>
        reportDropFailure(
          `Hylla cannot receive dropped files: ${reasonOf(err)}`,
        ),
      );

    return () => {
      disposed = true;
      setTarget(null);
      unlisten?.();
    };
  }, []);
}
