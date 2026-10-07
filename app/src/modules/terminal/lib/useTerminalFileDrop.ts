import { dropPointToCss, NO_PATH_DROP } from "@/lib/dropPoint";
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
 * shell-quoted path(s) on drop. Drops outside any terminal leaf are left to
 * what is there; a drop on a terminal that cannot be typed is shown, never
 * dropped silently. */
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
          if (leafId === null) return;
          if (!p.paths.length) {
            reportDropFailure(NO_PATH_DROP);
            return;
          }
          const pasted = pasteIntoLeaf(leafId, formatDroppedPaths(p.paths));
          if (pasted.reached) {
            clearDropFailure();
          } else {
            reportDropFailure(
              `The terminal is not taking input right now: ${pasted.reason}.`,
            );
          }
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
