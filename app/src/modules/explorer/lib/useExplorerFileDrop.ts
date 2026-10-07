import { dropPointToCss, NO_PATH_DROP } from "@/lib/dropPoint";
import {
  clearDropFailure,
  reasonOf,
  reportDropFailure,
} from "@/modules/terminal/lib/terminalClipboard";
import { currentWorkspaceEnv } from "@/modules/workspace";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";

type Options = {
  rootPath: string | null;
  isDir: (path: string) => boolean | undefined;
  onCopied: (destDir: string) => void;
  /** False for a list that takes no files: a drop on it copies nothing. */
  enabled?: boolean;
};

function parentDir(path: string): string {
  const i = path.lastIndexOf("/");
  return i > 0 ? path.slice(0, i) : path;
}

function dirAt(
  position: { x: number; y: number },
  rootPath: string | null,
  isDir: (p: string) => boolean | undefined,
): string | null {
  const { x, y } = dropPointToCss(position);
  const el = document.elementFromPoint(x, y) as HTMLElement | null;
  if (!el) return null;
  const row = el.closest<HTMLElement>("[data-fs-path]");
  if (row) {
    const p = row.getAttribute("data-fs-path") as string;
    return isDir(p) ? p : parentDir(p);
  }
  if (el.closest("[data-explorer-drop]")) return rootPath;
  return null;
}

// Accepts files dropped from the OS onto an explorer folder (copy, not move),
// via Tauri's native drag-drop. One webview-level listener; ignores drops that
// land outside the explorer (the terminal handles its own).
export function useExplorerFileDrop({
  rootPath,
  isDir,
  onCopied,
  enabled = true,
}: Options) {
  const [targetDir, setTargetDir] = useState<string | null>(null);
  const optsRef = useRef({ rootPath, isDir, onCopied });
  optsRef.current = { rootPath, isDir, onCopied };

  useEffect(() => {
    if (!enabled) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;

    void getCurrentWebview()
      .onDragDropEvent((e) => {
        const p = e.payload;
        const { rootPath, isDir, onCopied } = optsRef.current;
        if (p.type === "enter" || p.type === "over") {
          setTargetDir(dirAt(p.position, rootPath, isDir));
          return;
        }
        if (p.type === "leave") {
          setTargetDir(null);
          return;
        }
        if (p.type === "drop") {
          const dir = dirAt(p.position, rootPath, isDir);
          setTargetDir(null);
          if (!dir) return;
          if (p.paths.length === 0) {
            toast.error(NO_PATH_DROP);
            return;
          }
          void invoke("fs_copy", {
            sources: p.paths,
            destDir: dir,
            workspace: currentWorkspaceEnv(),
          })
            .then(() => {
              clearDropFailure();
              onCopied(dir);
            })
            .catch((err) => toast.error(`Copy failed: ${String(err)}`));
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
      setTargetDir(null);
      unlisten?.();
    };
  }, [enabled]);

  return { externalTargetDir: targetDir };
}
