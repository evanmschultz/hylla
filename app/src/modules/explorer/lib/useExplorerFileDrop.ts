import { dropPointToCss, NO_PATH_DROP } from "@/lib/dropPoint";
import { listenFileDrops } from "@/lib/fileDrop";
import { currentWorkspaceEnv } from "@/modules/workspace";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";

type Options = {
  rootPath: string | null;
  isDir: (path: string) => boolean | undefined;
  onCopied: (destDir: string) => void;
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
// screenshots and pictures included once the app has saved them. One
// webview-level listener; ignores drops that land outside the explorer (the
// terminal handles its own).
export function useExplorerFileDrop({ rootPath, isDir, onCopied }: Options) {
  const [targetDir, setTargetDir] = useState<string | null>(null);
  const optsRef = useRef({ rootPath, isDir, onCopied });
  optsRef.current = { rootPath, isDir, onCopied };

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;

    listenFileDrops({
      hover: (position) => {
        const { rootPath, isDir } = optsRef.current;
        setTargetDir(position && dirAt(position, rootPath, isDir));
      },
      drop: ({ position, paths, problems }) => {
        const { rootPath, isDir, onCopied } = optsRef.current;
        const dir = dirAt(position, rootPath, isDir);
        setTargetDir(null);
        if (!dir) return;
        for (const problem of problems) toast.error(problem);
        if (paths.length === 0) {
          if (problems.length === 0) toast.error(NO_PATH_DROP);
          return;
        }
        void invoke("fs_copy", {
          sources: paths,
          destDir: dir,
          workspace: currentWorkspaceEnv(),
        })
          .then(() => onCopied(dir))
          .catch((err) => toast.error(`Copy failed: ${String(err)}`));
      },
    })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch((err) =>
        console.error("[hylla] explorer drop listen failed:", err),
      );

    return () => {
      disposed = true;
      setTargetDir(null);
      unlisten?.();
    };
  }, []);

  return { externalTargetDir: targetDir };
}
