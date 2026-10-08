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
import { leafLocalCwd } from "./useTerminalSession";

function leafIdAt(position: { x: number; y: number }): number | null {
  const { x, y } = dropPointToCss(position);
  const el = document.elementFromPoint(x, y);
  const leafEl = el?.closest<HTMLElement>("[data-pane-leaf]");
  if (!leafEl) return null;
  const id = Number(leafEl.dataset.paneLeaf);
  return Number.isFinite(id) ? id : null;
}

async function dropOnLeaf(leafId: number, tauriPaths: string[]) {
  const { paths, problems } = await keptDrop(tauriPaths, leafLocalCwd(leafId));
  if (!paths.length) {
    reportDropFailure(problems.join(" ") || NO_PATH_DROP);
    return;
  }
  const pasted = pasteIntoLeaf(leafId, formatDroppedPaths(paths));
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
 * there; a drop that cannot be typed, or with an item that could not be kept,
 * is shown, never dropped silently. */
export function useTerminalFileDrop(): void {
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    const setTarget = useTerminalDropStore.getState().setTarget;

    void getCurrentWebview()
      .onDragDropEvent((e) => {
        const p = e.payload;
        if (p.type === "enter" || p.type === "over") {
          setTarget(leafIdAt(p.position));
          return;
        }
        if (p.type === "leave") {
          setTarget(null);
          return;
        }
        if (p.type === "drop") {
          setTarget(null);
          const leafId = leafIdAt(p.position);
          if (leafId !== null) void dropOnLeaf(leafId, p.paths);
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
