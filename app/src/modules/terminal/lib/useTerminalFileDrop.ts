import { dropPointToCss, NO_PATH_DROP } from "@/lib/dropPoint";
import { listenFileDrops } from "@/lib/fileDrop";
import { useEffect } from "react";
import { useTerminalDropStore } from "./dropStore";
import { formatDroppedPaths } from "./quoteShellPath";
import { pasteIntoLeaf } from "./rendererPool";
import {
  clearDropFailure,
  reasonOf,
  reportDropFailure,
} from "./terminalClipboard";

function leafIdAt(position: { x: number; y: number }): number | null {
  const { x, y } = dropPointToCss(position);
  const el = document.elementFromPoint(x, y);
  const leafEl = el?.closest<HTMLElement>("[data-pane-leaf]");
  if (!leafEl) return null;
  const id = Number(leafEl.dataset.paneLeaf);
  return Number.isFinite(id) ? id : null;
}

/** Wires native OS file drops into the terminal pane under the cursor: shows a
 * drop overlay on that pane while dragging, and bracketed-pastes the
 * shell-quoted path(s) on drop, a screenshot or picture included once the app
 * has saved it. Drops outside any terminal leaf are left to what is there; a
 * drop on a terminal that cannot be typed, or with an item that could not be
 * kept, is shown, never dropped silently. */
export function useTerminalFileDrop(): void {
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    const setTarget = useTerminalDropStore.getState().setTarget;

    listenFileDrops({
      hover: (position) => setTarget(position && leafIdAt(position)),
      drop: ({ position, paths, problems }) => {
        setTarget(null);
        const leafId = leafIdAt(position);
        if (leafId === null) return;
        if (!paths.length) {
          reportDropFailure(problems.join(" ") || NO_PATH_DROP);
          return;
        }
        if (!pasteIntoLeaf(leafId, formatDroppedPaths(paths))) {
          reportDropFailure("The terminal under the drop is not open.");
        } else if (problems.length) {
          reportDropFailure(problems.join(" "));
        } else {
          clearDropFailure();
        }
      },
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
