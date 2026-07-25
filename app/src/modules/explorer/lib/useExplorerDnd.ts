import type { PointerEvent as ReactPointerEvent } from "react";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

type Options = {
  rootPath: string;
  isDir: (path: string) => boolean | undefined;
  onMove: (from: string, toDir: string) => void;
};

const THRESHOLD = 5;

function parentDir(path: string): string {
  const i = path.lastIndexOf("/");
  if (i > 0) return path.slice(0, i);
  return path.startsWith("/") ? "/" : path;
}

function isPathInRoot(path: string, root: string): boolean {
  if (!root) return false;
  return (
    path === root || path.startsWith(root.endsWith("/") ? root : `${root}/`)
  );
}

// Pointer-based, delegated on the container (no per-row handlers); sidesteps
// native HTML5 DnD which Tauri intercepts when dragDropEnabled is on. The ghost
// follows the cursor via direct DOM writes, so dragging re-renders only when the
// drop target changes, not on every move.
export function useExplorerDnd({ rootPath, isDir, onMove }: Options) {
  const [dragLabel, setDragLabel] = useState<string | null>(null);
  const [dropTargetDir, setDropTargetDir] = useState<string | null>(null);

  const ghostElRef = useRef<HTMLDivElement | null>(null);
  const lastPosRef = useRef({ x: 0, y: 0 });
  const dropTargetRef = useRef<string | null>(null);
  const suppressClickRef = useRef(false);
  const cleanupRef = useRef<(() => void) | null>(null);
  const optsRef = useRef({ rootPath, isDir, onMove });

  // Keep the delegated handlers stable without exposing an abandoned render's
  // root or callbacks to pointer events from the committed tree.
  useLayoutEffect(() => {
    if (optsRef.current.rootPath !== rootPath) cleanupRef.current?.();
    optsRef.current = { rootPath, isDir, onMove };
  }, [rootPath, isDir, onMove]);

  const placeGhost = useCallback((x: number, y: number) => {
    lastPosRef.current = { x, y };
    const g = ghostElRef.current;
    if (g) {
      g.style.left = `${x + 12}px`;
      g.style.top = `${y + 8}px`;
    }
  }, []);

  const ghostRef = useCallback(
    (el: HTMLDivElement | null) => {
      ghostElRef.current = el;
      if (el) placeGhost(lastPosRef.current.x, lastPosRef.current.y);
    },
    [placeGhost],
  );

  const onPointerDown = useCallback(
    (e: ReactPointerEvent) => {
      if (e.button !== 0) return;
      cleanupRef.current?.();
      const dragSurface = e.currentTarget as HTMLElement;
      const el = (e.target as HTMLElement).closest<HTMLElement>(
        "[data-fs-path]",
      );
      if (!el || !dragSurface.contains(el)) return;
      const sourceSurface = el.closest<HTMLElement>("[data-explorer-drop]");
      if (sourceSurface !== dragSurface) return;
      const source = el.getAttribute("data-fs-path");
      const dragRoot = optsRef.current.rootPath;
      if (!source || !isPathInRoot(source, dragRoot)) return;
      const name = source.slice(source.lastIndexOf("/") + 1);
      const sx = e.clientX;
      const sy = e.clientY;
      let active = false;

      const move = (ev: PointerEvent) => {
        if (optsRef.current.rootPath !== dragRoot) {
          end(false);
          return;
        }
        if (!active) {
          if (Math.hypot(ev.clientX - sx, ev.clientY - sy) < THRESHOLD) return;
          active = true;
          lastPosRef.current = { x: ev.clientX, y: ev.clientY };
          setDragLabel(name);
        }
        placeGhost(ev.clientX, ev.clientY);
        const hit = document.elementFromPoint(ev.clientX, ev.clientY);
        const hitSurface =
          hit?.closest<HTMLElement>("[data-explorer-drop]") ?? null;
        const hitPathElement =
          hit?.closest<HTMLElement>("[data-fs-path]") ?? null;
        const hitPath =
          hitPathElement !== null && dragSurface.contains(hitPathElement)
            ? hitPathElement.getAttribute("data-fs-path")
            : null;
        let target: string | null = null;
        if (hitSurface === dragSurface) {
          if (hitPath === null) {
            target = dragRoot;
          } else if (isPathInRoot(hitPath, dragRoot)) {
            const candidate = optsRef.current.isDir(hitPath)
              ? hitPath
              : parentDir(hitPath);
            if (isPathInRoot(candidate, dragRoot)) target = candidate;
          }
        }
        const valid =
          target !== null &&
          target !== source &&
          !target.startsWith(`${source}/`) &&
          parentDir(source) !== target
            ? target
            : null;
        if (dropTargetRef.current !== valid) {
          dropTargetRef.current = valid;
          setDropTargetDir(valid);
        }
      };
      const detach = () => {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
        window.removeEventListener("pointercancel", cancel);
        cleanupRef.current = null;
      };
      const end = (commit: boolean) => {
        detach();
        const target = dropTargetRef.current;
        const canCommit =
          commit && optsRef.current.rootPath === dragRoot && target !== null;
        if (active && canCommit) {
          optsRef.current.onMove(source, target);
        }
        if (active) {
          suppressClickRef.current = true;
          setTimeout(() => {
            suppressClickRef.current = false;
          }, 0);
        }
        dropTargetRef.current = null;
        setDragLabel(null);
        setDropTargetDir(null);
      };
      const up = () => end(true);
      const cancel = () => end(false);
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
      window.addEventListener("pointercancel", cancel);
      cleanupRef.current = cancel;
    },
    [placeGhost],
  );

  const onClickCapture = useCallback((e: React.MouseEvent) => {
    if (suppressClickRef.current) {
      suppressClickRef.current = false;
      e.preventDefault();
      e.stopPropagation();
    }
  }, []);

  useEffect(() => () => cleanupRef.current?.(), []);

  return { ghostRef, dragLabel, dropTargetDir, onPointerDown, onClickCapture };
}
