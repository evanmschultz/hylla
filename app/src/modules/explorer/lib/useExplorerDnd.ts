import {
  currentWorkspaceScopeKey,
  useWorkspaceEnvStore,
  workspaceScopeKey,
} from "@/modules/workspace";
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

/**
 * How long a finger rests on a row before it lifts the row to move. A finger
 * that slides first is scrolling, and a list too short to scroll gets no
 * cancel from the browser to say so, so only a held finger is a drag. Short
 * of the 700 ms after which the row's menu opens instead.
 */
export const LONG_PRESS_MS = 500;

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

/** Require the nearest drop surface to be the exact delegated owner. */
export function isExactExplorerSurface(
  ownerSurface: unknown,
  nearestSurface: unknown,
): boolean {
  return ownerSurface === nearestSurface;
}

type ExplorerDropTargetInput = {
  root: string;
  source: string;
  ownerSurface: unknown;
  hitSurface: unknown;
  hitPath: string | null;
  hitPathOwned: boolean;
  isDir: (path: string) => boolean | undefined;
};

/** Resolve a path-fenced drop directory owned by one explorer surface. */
export function resolveExplorerDropTarget({
  root,
  source,
  ownerSurface,
  hitSurface,
  hitPath,
  hitPathOwned,
  isDir,
}: ExplorerDropTargetInput): string | null {
  if (!isExactExplorerSurface(ownerSurface, hitSurface)) return null;

  let target: string | null = null;
  if (hitPath === null) {
    target = root;
  } else if (hitPathOwned && isPathInRoot(hitPath, root)) {
    const candidate = isDir(hitPath) ? hitPath : parentDir(hitPath);
    if (isPathInRoot(candidate, root)) target = candidate;
  }

  if (
    target === null ||
    target === source ||
    target.startsWith(`${source}/`) ||
    parentDir(source) === target
  ) {
    return null;
  }
  return target;
}

/** Immutable authority captured when one pointer begins an explorer drag. */
export type ExplorerDragSession = {
  pointerId: number;
  root: string;
  workspaceKey: string;
  source: string;
  /**
   * Whether the gesture may become a drag: at once for a mouse, only after a
   * long press for a finger or pen.
   */
  held: boolean;
  active: boolean;
  target: string | null;
};

type ExplorerDragEvent =
  | {
      type: "move";
      pointerId: number;
      distance: number;
      target: string | null;
    }
  | { type: "lift"; pointerId: number }
  | {
      type: "finish";
      pointerId: number;
      commit: boolean;
      currentRoot: string;
      currentWorkspaceKey: string;
    }
  | { type: "root-change" };

/** State transition plus the only authorized move side effect. */
export type ExplorerDragTransition = {
  session: ExplorerDragSession | null;
  cleanup: boolean;
  suppressClick: boolean;
  move: { from: string; toDir: string } | null;
};

/** Advance one owner-pointer drag without granting foreign cleanup authority. */
export function transitionExplorerDrag(
  session: ExplorerDragSession | null,
  event: ExplorerDragEvent,
): ExplorerDragTransition {
  if (session === null) {
    return {
      session: null,
      cleanup: false,
      suppressClick: false,
      move: null,
    };
  }

  if (event.type === "root-change") {
    return {
      session: null,
      cleanup: true,
      suppressClick: session.active,
      move: null,
    };
  }

  if (event.pointerId !== session.pointerId) {
    return {
      session,
      cleanup: false,
      suppressClick: false,
      move: null,
    };
  }

  if (event.type === "lift") {
    return {
      session: { ...session, held: true, active: true },
      cleanup: false,
      suppressClick: false,
      move: null,
    };
  }

  if (event.type === "move") {
    if (!session.active && event.distance < THRESHOLD) {
      return {
        session,
        cleanup: false,
        suppressClick: false,
        move: null,
      };
    }
    // A finger that slides before the row lifts is scrolling: the gesture
    // ends here and can never move anything.
    if (!session.held) {
      return {
        session: null,
        cleanup: true,
        suppressClick: false,
        move: null,
      };
    }
    return {
      session: { ...session, active: true, target: event.target },
      cleanup: false,
      suppressClick: false,
      move: null,
    };
  }

  const move =
    event.commit &&
    session.active &&
    event.currentRoot === session.root &&
    event.currentWorkspaceKey === session.workspaceKey &&
    session.target !== null
      ? { from: session.source, toDir: session.target }
      : null;
  return {
    session: null,
    cleanup: true,
    suppressClick: session.active,
    move,
  };
}

// Pointer-based, delegated on the container (no per-row handlers); sidesteps
// native HTML5 DnD which Tauri intercepts when dragDropEnabled is on. The ghost
// follows the cursor via direct DOM writes, so dragging re-renders only when the
// drop target changes, not on every move.
export function useExplorerDnd({ rootPath, isDir, onMove }: Options) {
  const workspaceKey = useWorkspaceEnvStore((state) =>
    workspaceScopeKey(state.env),
  );
  const [dragLabel, setDragLabel] = useState<string | null>(null);
  const [dropTargetDir, setDropTargetDir] = useState<string | null>(null);

  const ghostElRef = useRef<HTMLDivElement | null>(null);
  const lastPosRef = useRef({ x: 0, y: 0 });
  const dropTargetRef = useRef<string | null>(null);
  const suppressClickRef = useRef(false);
  const cleanupRef = useRef<(() => void) | null>(null);
  const optsRef = useRef({ rootPath, workspaceKey, isDir, onMove });

  // Keep the delegated handlers stable without exposing an abandoned render's
  // root or callbacks to pointer events from the committed tree.
  useLayoutEffect(() => {
    if (
      optsRef.current.rootPath !== rootPath ||
      optsRef.current.workspaceKey !== workspaceKey
    ) {
      cleanupRef.current?.();
    }
    optsRef.current = { rootPath, workspaceKey, isDir, onMove };
  }, [rootPath, workspaceKey, isDir, onMove]);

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
      if (!isExactExplorerSurface(dragSurface, sourceSurface)) return;
      const source = el.getAttribute("data-fs-path");
      const dragRoot = optsRef.current.rootPath;
      if (!source || !isPathInRoot(source, dragRoot)) return;
      const name = source.slice(source.lastIndexOf("/") + 1);
      const sx = e.clientX;
      const sy = e.clientY;
      // A mouse means what it does; a finger or pen first has to hold still.
      const byHand = e.pointerType !== "mouse";
      let session: ExplorerDragSession | null = {
        pointerId: e.pointerId,
        root: dragRoot,
        workspaceKey: optsRef.current.workspaceKey,
        source,
        held: !byHand,
        active: false,
        target: null,
      };

      // Once a finger has lifted a row the page must not scroll under it,
      // or the browser takes the gesture back mid-drag. A pointer event
      // cannot stop a scroll; only a touch event that is not passive can.
      const holdPage = (ev: TouchEvent) => ev.preventDefault();
      const lift = () => {
        holdTimer = null;
        if (session === null) return;
        session = transitionExplorerDrag(session, {
          type: "lift",
          pointerId: session.pointerId,
        }).session;
        // The row the finger holds comes up under it, so the reader sees
        // what they are about to move before anything moves.
        lastPosRef.current = { x: sx, y: sy };
        setDragLabel(name);
        window.addEventListener("touchmove", holdPage, { passive: false });
      };
      let holdTimer: ReturnType<typeof setTimeout> | null = byHand
        ? setTimeout(lift, LONG_PRESS_MS)
        : null;

      const move = (ev: PointerEvent) => {
        if (
          optsRef.current.rootPath !== dragRoot ||
          currentWorkspaceScopeKey() !== session?.workspaceKey
        ) {
          end(false);
          return;
        }
        if (session === null || ev.pointerId !== session.pointerId) return;
        const wasActive = session.active;
        const distance = Math.hypot(ev.clientX - sx, ev.clientY - sy);
        if (!wasActive && distance < THRESHOLD) return;
        if (!session.held) {
          // A slide before the hold: a scroll, which ends the gesture.
          settle(
            transitionExplorerDrag(session, {
              type: "move",
              pointerId: ev.pointerId,
              distance,
              target: null,
            }),
          );
          return;
        }
        if (!wasActive) {
          lastPosRef.current = { x: ev.clientX, y: ev.clientY };
          setDragLabel(name);
        }
        placeGhost(ev.clientX, ev.clientY);
        const hit = document.elementFromPoint(ev.clientX, ev.clientY);
        const hitSurface =
          hit?.closest<HTMLElement>("[data-explorer-drop]") ?? null;
        const hitPathElement =
          hit?.closest<HTMLElement>("[data-fs-path]") ?? null;
        const hitPath = hitPathElement?.getAttribute("data-fs-path") ?? null;
        const valid = resolveExplorerDropTarget({
          root: dragRoot,
          source,
          ownerSurface: dragSurface,
          hitSurface,
          hitPath,
          hitPathOwned:
            hitPathElement !== null && dragSurface.contains(hitPathElement),
          isDir: optsRef.current.isDir,
        });
        const transition = transitionExplorerDrag(session, {
          type: "move",
          pointerId: ev.pointerId,
          distance,
          target: valid,
        });
        session = transition.session;
        if (dropTargetRef.current !== valid) {
          dropTargetRef.current = valid;
          setDropTargetDir(valid);
        }
      };
      const detach = () => {
        if (holdTimer !== null) clearTimeout(holdTimer);
        holdTimer = null;
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
        window.removeEventListener("pointercancel", cancel);
        window.removeEventListener("touchmove", holdPage);
        cleanupRef.current = null;
      };
      const end = (commit: boolean, pointerId?: number) =>
        settle(
          transitionExplorerDrag(
            session,
            pointerId === undefined
              ? { type: "root-change" }
              : {
                  type: "finish",
                  pointerId,
                  commit,
                  currentRoot: optsRef.current.rootPath,
                  currentWorkspaceKey: currentWorkspaceScopeKey(),
                },
          ),
        );
      const settle = (transition: ExplorerDragTransition) => {
        session = transition.session;
        if (!transition.cleanup) return;
        detach();
        if (transition.move) {
          optsRef.current.onMove(transition.move.from, transition.move.toDir);
        }
        if (transition.suppressClick) {
          suppressClickRef.current = true;
          setTimeout(() => {
            suppressClickRef.current = false;
          }, 0);
        }
        dropTargetRef.current = null;
        setDragLabel(null);
        setDropTargetDir(null);
      };
      const up = (ev: PointerEvent) => end(true, ev.pointerId);
      const cancel = (ev: PointerEvent) => end(false, ev.pointerId);
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
      window.addEventListener("pointercancel", cancel);
      cleanupRef.current = () => end(false);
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

  /** Drops a gesture in progress, moving nothing: another control took it. */
  const cancel = useCallback(() => cleanupRef.current?.(), []);

  return {
    ghostRef,
    dragLabel,
    dropTargetDir,
    onPointerDown,
    onClickCapture,
    cancel,
  };
}
