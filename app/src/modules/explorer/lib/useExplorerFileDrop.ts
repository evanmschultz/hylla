import { dropPointToCss, NO_PATH_DROP } from "@/lib/dropPoint";
import { keptDrop } from "@/lib/fileDrop";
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

async function copyDrop(
  dir: string,
  tauriPaths: string[],
  onCopied: (destDir: string) => void,
) {
  const { paths, problems } = await keptDrop(tauriPaths, null);
  for (const problem of problems) toast.error(problem);
  if (paths.length === 0) {
    if (problems.length === 0) toast.error(NO_PATH_DROP);
    return;
  }
  try {
    await invoke("fs_copy", {
      sources: paths,
      destDir: dir,
      workspace: currentWorkspaceEnv(),
    });
    onCopied(dir);
  } catch (err) {
    toast.error(`Copy failed: ${String(err)}`);
  }
}

// Accepts files dropped from the OS onto an explorer folder (copy, not move),
// via Tauri's native drag-drop, a file macOS removes after the drag copied
// from the app's kept copy. One webview-level listener; ignores drops that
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

    void Promise.resolve()
      .then(() =>
        getCurrentWebview().onDragDropEvent((e) => {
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
            if (dir) void copyDrop(dir, p.paths, onCopied);
          }
        }),
      )
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch((err) => {
        if (disposed) return;
        console.error("filesystem drop listener failed:", err);
        toast.error(
          "Dropped files cannot be received. Try opening the folder again.",
        );
      });

    return () => {
      disposed = true;
      setTargetDir(null);
      unlisten?.();
    };
  }, [enabled]);

  return { externalTargetDir: targetDir };
}
