import { usePreferencesStore } from "@/modules/settings/preferences";
import { currentWorkspaceEnv } from "@/modules/workspace";
import { invoke } from "@tauri-apps/api/core";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { listenFsChanged, watchAdd, watchRemove } from "./watch";

export type DirEntry = {
  name: string;
  kind: "file" | "dir" | "symlink";
  size: number;
  mtime: number;
  gitignored: boolean;
};

type ChildrenState =
  | { status: "idle" }
  | { status: "loading" }
  | { status: "loaded"; entries: DirEntry[] }
  | { status: "error"; message: string };

type TreeState = Record<string, ChildrenState>;

export type PendingCreate = {
  parentPath: string;
  kind: "file" | "dir";
};

export function joinPath(parent: string, name: string): string {
  if (parent.endsWith("/")) return `${parent}${name}`;
  return `${parent}/${name}`;
}

export function dirname(path: string): string {
  const i = path.lastIndexOf("/");
  if (i <= 0) return "/";
  return path.slice(0, i);
}

const EXPANSION_CACHE_LIMIT = 8;
const expansionCache = new Map<string, string[]>();

function rememberExpansion(root: string, expanded: Set<string>): void {
  expansionCache.delete(root);
  if (expanded.size > 0) expansionCache.set(root, [...expanded]);
  while (expansionCache.size > EXPANSION_CACHE_LIMIT) {
    const oldest = expansionCache.keys().next().value;
    if (oldest === undefined) break;
    expansionCache.delete(oldest);
  }
}

function recallExpansion(root: string): string[] {
  const v = expansionCache.get(root);
  if (!v) return [];
  expansionCache.delete(root);
  expansionCache.set(root, v);
  return v;
}

function isUnder(key: string, root: string): boolean {
  return key === root || key.startsWith(`${root}/`);
}

// mtime/size are ignored on purpose: the tree never renders them, so a watcher
// refetch that only bumps mtime (saving a file) must not count as a change.
function sameDirListing(a: DirEntry[], b: DirEntry[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (
      a[i].name !== b[i].name ||
      a[i].kind !== b[i].kind ||
      a[i].gitignored !== b[i].gitignored
    )
      return false;
  }
  return true;
}

type Options = {
  onPathRenamed?: (from: string, to: string) => void;
  onPathDeleted?: (path: string) => void;
};

export function useFileTree(rootPath: string | null, options?: Options) {
  const showHidden = usePreferencesStore((s) => s.showHidden);
  const showHiddenRef = useRef(showHidden);
  const gitDecorations = usePreferencesStore((s) => s.explorerGitDecorations);
  const gitDecorationsRef = useRef(gitDecorations);
  const [nodes, setNodes] = useState<TreeState>({});
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [pendingCreate, setPendingCreate] = useState<PendingCreate | null>(
    null,
  );
  const [renaming, setRenaming] = useState<string | null>(null);

  const expandedRef = useRef(expanded);
  const nodesRef = useRef(nodes);
  const watchedRef = useRef<Set<string>>(new Set());
  const rootPathRef = useRef(rootPath);
  const rootEpochRef = useRef(0);
  const requestGenerationsRef = useRef<Map<string, number>>(new Map());
  const inFlightGenerationsRef = useRef<Map<string, number>>(new Map());
  const previousPreferencesRef = useRef({ showHidden, gitDecorations });
  const previousPreferenceRootRef = useRef(rootPath);

  // Callbacks intentionally stay stable while reading the latest render through
  // refs. Synchronize after commit but before passive effects so callbacks never
  // observe an abandoned concurrent render or the previous committed snapshot.
  useLayoutEffect(() => {
    showHiddenRef.current = showHidden;
    gitDecorationsRef.current = gitDecorations;
    expandedRef.current = expanded;
    nodesRef.current = nodes;
  }, [showHidden, gitDecorations, expanded, nodes]);

  // Invalidate the old root at commit time. Passive effects may run after an
  // already-resolved directory promise, so waiting for the root-fetch effect
  // would leave a window where stale work could still update the new tree.
  useLayoutEffect(() => {
    rootPathRef.current = rootPath;
    rootEpochRef.current += 1;
    requestGenerationsRef.current.clear();
    inFlightGenerationsRef.current.clear();
    nodesRef.current = {};
  }, [rootPath]);

  const fetchChildren = useCallback(async (path: string) => {
    const requestRoot = rootPathRef.current;
    const requestEpoch = rootEpochRef.current;
    const requestGeneration =
      (requestGenerationsRef.current.get(path) ?? 0) + 1;
    requestGenerationsRef.current.set(path, requestGeneration);
    inFlightGenerationsRef.current.set(path, requestGeneration);
    const isCurrentRequest = () =>
      rootPathRef.current === requestRoot &&
      rootEpochRef.current === requestEpoch &&
      requestGenerationsRef.current.get(path) === requestGeneration;

    if (nodesRef.current[path]?.status !== "loaded") {
      setNodes((s) =>
        isCurrentRequest() ? { ...s, [path]: { status: "loading" } } : s,
      );
    }
    try {
      const entries = await invoke<DirEntry[]>("fs_read_dir", {
        path,
        showHidden: showHiddenRef.current,
        gitDecorations: gitDecorationsRef.current,
        workspace: currentWorkspaceEnv(),
      });
      if (!isCurrentRequest()) return;

      const prev = nodesRef.current[path];
      if (prev?.status === "loaded" && sameDirListing(prev.entries, entries)) {
        return;
      }

      const liveDirs = new Set(
        entries
          .filter((e) => e.kind === "dir")
          .map((e) => joinPath(path, e.name)),
      );
      const removedRoots: string[] = [];
      for (const key of Object.keys(nodesRef.current)) {
        if (dirname(key) === path && !liveDirs.has(key)) removedRoots.push(key);
      }
      const dead = new Set<string>();
      if (removedRoots.length > 0) {
        const candidates = new Set<string>([
          ...Object.keys(nodesRef.current),
          ...expandedRef.current,
          ...watchedRef.current,
        ]);
        for (const k of candidates) {
          if (removedRoots.some((r) => isUnder(k, r))) dead.add(k);
        }
      }

      setNodes((s) => {
        if (!isCurrentRequest()) return s;
        const next: TreeState = {};
        for (const [k, v] of Object.entries(s)) if (!dead.has(k)) next[k] = v;
        next[path] = { status: "loaded", entries };
        return next;
      });

      if (dead.size > 0) {
        setExpanded((c) => {
          if (!isCurrentRequest()) return c;
          let changed = false;
          const n = new Set(c);
          for (const d of dead) if (n.delete(d)) changed = true;
          return changed ? n : c;
        });
      }
    } catch (e) {
      if (!isCurrentRequest()) return;
      setNodes((s) =>
        isCurrentRequest()
          ? {
              ...s,
              [path]: { status: "error", message: String(e) },
            }
          : s,
      );
    } finally {
      if (
        isCurrentRequest() &&
        inFlightGenerationsRef.current.get(path) === requestGeneration
      ) {
        inFlightGenerationsRef.current.delete(path);
      }
    }
  }, []);

  /** Re-list directories that are loaded or have a read in flight. Including
   * the explicit in-flight map handles a preference change before React commits
   * that request's loading state. Starting a new generation makes the old
   * preference read unable to publish. */
  const refetchVisible = useCallback(() => {
    const paths = new Set(inFlightGenerationsRef.current.keys());
    for (const [path, state] of Object.entries(nodesRef.current)) {
      if (state.status === "loaded" || state.status === "loading") {
        paths.add(path);
      }
    }
    for (const path of paths) void fetchChildren(path);
  }, [fetchChildren]);

  // Root change → restore the cached expansion for this root and persist the
  // outgoing root's expansion on the way out.
  useEffect(() => {
    if (!rootPath) {
      setNodes({});
      setExpanded(new Set());
      setPendingCreate(null);
      setRenaming(null);
      return;
    }
    setPendingCreate(null);
    setRenaming(null);

    const restored = recallExpansion(rootPath);
    setExpanded(new Set(restored));
    setNodes({});

    void fetchChildren(rootPath);
    for (const d of restored) void fetchChildren(d);

    return () => {
      rememberExpansion(rootPath, expandedRef.current);
    };
  }, [rootPath, fetchChildren]);

  // The committed root and expansion set are the only watch authority. Keeping
  // reconciliation in a post-commit effect prevents a deferred state updater,
  // stale fetch generation, or abandoned render from changing external watch
  // ownership independently of the tree the user can actually see.
  useEffect(() => {
    const desired = new Set<string>();
    if (rootPath) {
      desired.add(rootPath);
      for (const path of expanded) {
        if (isUnder(path, rootPath)) desired.add(path);
      }
    }

    const toRemove: string[] = [];
    for (const path of watchedRef.current) {
      if (!desired.has(path)) {
        watchedRef.current.delete(path);
        toRemove.push(path);
      }
    }

    const toAdd: string[] = [];
    for (const path of desired) {
      if (!watchedRef.current.has(path)) {
        watchedRef.current.add(path);
        toAdd.push(path);
      }
    }

    watchRemove(toRemove);
    watchAdd(toAdd);
  }, [rootPath, expanded]);

  useEffect(
    () => () => {
      const watched = [...watchedRef.current];
      watchedRef.current.clear();
      watchRemove(watched);
    },
    [],
  );

  useEffect(() => {
    let alive = true;
    let unlisten: (() => void) | undefined;
    void listenFsChanged((paths) => {
      const current = nodesRef.current;
      const dirs = new Set<string>();
      for (const p of paths) {
        const parent = dirname(p);
        if (current[parent]?.status === "loaded") dirs.add(parent);
        if (current[p]?.status === "loaded") dirs.add(p);
      }
      for (const d of dirs) void fetchChildren(d);
    }).then((un) => {
      if (alive) unlisten = un;
      else un();
    });
    return () => {
      alive = false;
      unlisten?.();
    };
  }, [fetchChildren]);

  useEffect(() => {
    const previous = previousPreferencesRef.current;
    const changed =
      previous.showHidden !== showHidden ||
      previous.gitDecorations !== gitDecorations;
    const rootChanged = previousPreferenceRootRef.current !== rootPath;
    previousPreferencesRef.current = { showHidden, gitDecorations };
    previousPreferenceRootRef.current = rootPath;

    // Layout synchronization makes these preferences authoritative before this
    // passive effect. Skip the initial/root-only effect so the root restoration
    // reads remain exactly once; only an actual preference change supersedes
    // loaded and in-flight generations.
    showHiddenRef.current = showHidden;
    gitDecorationsRef.current = gitDecorations;
    if (rootPath && changed && !rootChanged) refetchVisible();
  }, [showHidden, gitDecorations, rootPath, refetchVisible]);

  const toggle = useCallback(
    (path: string) => {
      if (expandedRef.current.has(path)) {
        setExpanded((curr) => {
          const next = new Set(curr);
          next.delete(path);
          return next;
        });
      } else {
        setExpanded((curr) => {
          const next = new Set(curr);
          next.add(path);
          return next;
        });
        void fetchChildren(path);
      }
    },
    [fetchChildren],
  );

  const expand = useCallback(
    (path: string) => {
      if (expandedRef.current.has(path)) return;
      setExpanded((curr) => {
        const next = new Set(curr);
        next.add(path);
        return next;
      });
      void fetchChildren(path);
    },
    [fetchChildren],
  );

  const refresh = useCallback(
    (path: string) => {
      void fetchChildren(path);
    },
    [fetchChildren],
  );

  // --- mutations ---

  const beginCreate = useCallback(
    (parentPath: string, kind: "file" | "dir") => {
      setRenaming(null);
      setPendingCreate({ parentPath, kind });
      // Ensure the parent is expanded so the input row is visible.
      if (rootPath && parentPath !== rootPath) {
        setExpanded((curr) => {
          if (curr.has(parentPath)) return curr;
          const next = new Set(curr);
          next.add(parentPath);
          return next;
        });
      }
      if (!nodesRef.current[parentPath]) void fetchChildren(parentPath);
    },
    [rootPath, fetchChildren],
  );

  const cancelCreate = useCallback(() => setPendingCreate(null), []);

  const commitCreate = useCallback(
    async (name: string) => {
      if (!pendingCreate) return;
      const mutationRoot = rootPathRef.current;
      const mutationEpoch = rootEpochRef.current;
      const isCurrentMutation = () =>
        rootPathRef.current === mutationRoot &&
        rootEpochRef.current === mutationEpoch;
      const trimmed = name.trim();
      if (!trimmed) {
        setPendingCreate(null);
        return;
      }
      const path = joinPath(pendingCreate.parentPath, trimmed);
      const cmd =
        pendingCreate.kind === "dir" ? "fs_create_dir" : "fs_create_file";
      try {
        await invoke(cmd, { path, workspace: currentWorkspaceEnv() });
        if (!isCurrentMutation()) return;
        await fetchChildren(pendingCreate.parentPath);
      } catch (e) {
        if (isCurrentMutation()) console.error(`${cmd} failed:`, e);
      } finally {
        if (isCurrentMutation()) setPendingCreate(null);
      }
    },
    [pendingCreate, fetchChildren],
  );

  const beginRename = useCallback((path: string) => {
    setPendingCreate(null);
    setRenaming(path);
  }, []);

  const cancelRename = useCallback(() => setRenaming(null), []);

  const commitRename = useCallback(
    async (newName: string) => {
      if (!renaming) return;
      const mutationRoot = rootPathRef.current;
      const mutationEpoch = rootEpochRef.current;
      const isCurrentMutation = () =>
        rootPathRef.current === mutationRoot &&
        rootEpochRef.current === mutationEpoch;
      const trimmed = newName.trim();
      const parent = dirname(renaming);
      const oldName = renaming.slice(parent === "/" ? 1 : parent.length + 1);
      if (!trimmed || trimmed === oldName) {
        setRenaming(null);
        return;
      }
      const to = joinPath(parent, trimmed);
      try {
        await invoke("fs_rename", {
          from: renaming,
          to,
          workspace: currentWorkspaceEnv(),
        });
        if (!isCurrentMutation()) return;
        options?.onPathRenamed?.(renaming, to);
        await fetchChildren(parent);
      } catch (e) {
        if (isCurrentMutation()) console.error("fs_rename failed:", e);
      } finally {
        if (isCurrentMutation()) setRenaming(null);
      }
    },
    [renaming, fetchChildren, options],
  );

  const deletePath = useCallback(
    async (path: string) => {
      const mutationRoot = rootPathRef.current;
      const mutationEpoch = rootEpochRef.current;
      const isCurrentMutation = () =>
        rootPathRef.current === mutationRoot &&
        rootEpochRef.current === mutationEpoch;
      try {
        await invoke("fs_delete", { path, workspace: currentWorkspaceEnv() });
        if (!isCurrentMutation()) return;
        options?.onPathDeleted?.(path);
        await fetchChildren(dirname(path));
      } catch (e) {
        if (isCurrentMutation()) console.error("fs_delete failed:", e);
      }
    },
    [fetchChildren, options],
  );

  const movePath = useCallback(
    async (from: string, toDir: string) => {
      const mutationRoot = rootPathRef.current;
      const mutationEpoch = rootEpochRef.current;
      const isCurrentMutation = () =>
        rootPathRef.current === mutationRoot &&
        rootEpochRef.current === mutationEpoch;
      const name = from.slice(from.lastIndexOf("/") + 1);
      const to = joinPath(toDir, name);
      if (to === from) return;
      const target = nodesRef.current[toDir];
      if (
        target?.status === "loaded" &&
        target.entries.some((e) => e.name === name)
      ) {
        console.warn(`move skipped: "${name}" already exists in ${toDir}`);
        return;
      }
      try {
        await invoke("fs_rename", {
          from,
          to,
          workspace: currentWorkspaceEnv(),
        });
        if (!isCurrentMutation()) return;
        options?.onPathRenamed?.(from, to);
        await Promise.all([fetchChildren(dirname(from)), fetchChildren(toDir)]);
      } catch (e) {
        if (isCurrentMutation()) console.error("fs_rename (move) failed:", e);
      }
    },
    [fetchChildren, options],
  );

  return {
    nodes,
    expanded,
    pendingCreate,
    renaming,
    toggle,
    expand,
    refresh,
    beginCreate,
    cancelCreate,
    commitCreate,
    beginRename,
    cancelRename,
    commitRename,
    deletePath,
    movePath,
    joinPath,
  };
}
