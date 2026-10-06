import { IS_MAC } from "@/lib/platform";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";

/** The event the app's drop catcher sends a drop's kept files by. */
export const FILE_DROP_EVENT = "hylla://file-drop";

/** A point in the units the platform's own drop event uses (see `dropPointToCss`). */
export type DropPoint = { x: number; y: number };

/** One drop, as every drop target receives it. */
export type FileDropped = {
  position: DropPoint;
  /** Files that exist now, in the order they were dragged. */
  paths: string[];
  /** What to tell the person about items that could not be kept. */
  problems: string[];
};

export type FileDropHandlers = {
  /** A drag is over `position`, or has left (`null`). */
  hover: (position: DropPoint | null) => void;
  drop: (drop: FileDropped) => void;
};

function reasonOf(e: unknown): string {
  if (e instanceof Error) return e.message || e.name;
  return String(e);
}

/**
 * Listens for files dropped on this window. A drag's hover comes from the
 * platform's own drop event. On macOS the drop itself comes from the app's
 * drop catcher, which keeps a screenshot thumbnail's file, a promised file or
 * a picture before the drag ends and they are gone; the platform's own drop
 * event then only ends the hover. Where the catcher did not start, the
 * platform's drop is used and every drop says why.
 *
 * @returns stops listening
 */
export async function listenFileDrops(
  on: FileDropHandlers,
): Promise<() => void> {
  let caught = false;
  let notCaught: string | null = null;
  if (IS_MAC) {
    try {
      caught = await invoke<boolean>("file_drop_capture");
    } catch (e) {
      notCaught = `Hylla is not catching dropped files: ${reasonOf(e)}`;
    }
  }
  const stopHover = await getCurrentWebview().onDragDropEvent((e) => {
    const p = e.payload;
    if (p.type === "enter" || p.type === "over") {
      on.hover(p.position);
      return;
    }
    on.hover(null);
    if (p.type === "drop" && !caught) {
      on.drop({
        position: p.position,
        paths: p.paths,
        problems: notCaught === null ? [] : [notCaught],
      });
    }
  });
  if (!caught) return stopHover;
  let stopDrop: () => void;
  try {
    stopDrop = await getCurrentWebviewWindow().listen<FileDropped>(
      FILE_DROP_EVENT,
      (e) => on.drop(e.payload),
    );
  } catch (e) {
    stopHover();
    throw e;
  }
  return () => {
    stopHover();
    stopDrop();
  };
}
