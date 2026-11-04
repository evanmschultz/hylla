import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  useWorkspaceEnvStore,
  type WorkspaceEnv,
  workspaceScopeKey,
} from "@/modules/workspace";
import { invoke } from "@tauri-apps/api/core";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { isUnderRoot, listenFsChanged, WatchLeaseSession } from "./watch";

export type DirEntry = {
  name: string;
  /** A link is never followed by the listing, so what it leads to is unknown. */
  kind: "file" | "dir" | "symlink";
  size: number;
  mtime: number;
  gitignored: boolean;
  /** OS privacy-guarded location: named only, never read until opened. */
  protected: boolean;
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

/** What one move did: where the item went, or why it stayed. */
export type MoveOutcome =
  | { moved: true; from: string; to: string }
  | { moved: false; reason: string };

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

const isUnder = isUnderRoot;

function cloneWorkspace(workspace: WorkspaceEnv): WorkspaceEnv {
  return workspace.kind === "wsl"
    ? { kind: "wsl", distro: workspace.distro }
    : { kind: "local" };
}

export type ExplorerWatchSession = Pick<
  WatchLeaseSession<string>,
  "close" | "reconcile"
>;

export type ExplorerWatchSessionFactory = (
  workspace: WorkspaceEnv,
) => ExplorerWatchSession;

type WatchTarget = {
  root: string;
  workspace: WorkspaceEnv;
  workspaceKey: string;
  paths: string[];
};

type CurrentWatchSession = {
  root: string;
  workspaceKey: string;
  session: ExplorerWatchSession;
  closePromise: Promise<void> | null;
  reconciledTarget: WatchTarget | null;
};

function watchPaths(root: string, expanded: ReadonlySet<string>): string[] {
  const paths = [root];
  for (const path of expanded) {
    if (path !== root && isUnder(path, root)) paths.push(path);
  }
  return paths;
}

/**
 * Serializes the Explorer's session lifecycle without letting a superseded
 * root or workspace publish watch ownership after its replacement.
 */
export class ExplorerWatchAuthority {
  private target: WatchTarget | null = null;
  private current: CurrentWatchSession | null = null;
  private worker: Promise<void> | null = null;
  private workVersion = 0;

  constructor(
    private readonly createSession: ExplorerWatchSessionFactory = (workspace) =>
      new WatchLeaseSession(workspace),
  ) {}

  update(
    root: string | null,
    expanded: ReadonlySet<string>,
    workspace: WorkspaceEnv,
  ): Promise<void> {
    const workspaceSnapshot = cloneWorkspace(workspace);
    this.target = root
      ? {
          root,
          workspace: workspaceSnapshot,
          workspaceKey: workspaceScopeKey(workspaceSnapshot),
          paths: watchPaths(root, expanded),
        }
      : null;
    this.workVersion += 1;
    if (this.current && !this.currentMatchesTarget()) {
      void this.beginClose(this.current).catch(() => undefined);
    }
    return this.ensureWorker();
  }

  close(): Promise<void> {
    this.target = null;
    this.workVersion += 1;
    if (this.current) {
      void this.beginClose(this.current).catch(() => undefined);
    }
    return this.ensureWorker();
  }

  private currentMatchesTarget(): boolean {
    return (
      this.current !== null &&
      this.target !== null &&
      this.current.closePromise === null &&
      this.current.root === this.target.root &&
      this.current.workspaceKey === this.target.workspaceKey
    );
  }

  private ensureWorker(): Promise<void> {
    if (!this.worker) this.worker = this.runWorker();
    return this.worker;
  }

  private beginClose(current: CurrentWatchSession): Promise<void> {
    if (!current.closePromise) current.closePromise = current.session.close();
    return current.closePromise;
  }

  private async runWorker(): Promise<void> {
    try {
      for (;;) {
        const version = this.workVersion;
        await this.drainOnce();
        if (version !== this.workVersion) continue;
        this.worker = null;
        return;
      }
    } catch (error) {
      this.worker = null;
      throw error;
    }
  }

  private async drainOnce(): Promise<void> {
    if (this.current && !this.currentMatchesTarget()) {
      const previous = this.current;
      this.current = null;
      await this.beginClose(previous);
    }

    const target = this.target;
    if (!target) return;

    if (!this.current) {
      this.current = {
        root: target.root,
        workspaceKey: target.workspaceKey,
        session: this.createSession(cloneWorkspace(target.workspace)),
        closePromise: null,
        reconciledTarget: null,
      };
    }
    const current = this.current;
    if (current.reconciledTarget === target) return;
    await current.session.reconcile(target.paths);
    if (this.current === current && this.target === target) {
      current.reconciledTarget = target;
    }
  }
}

export type ExplorerFsListenerHandle = {
  ready: Promise<void>;
  isCurrent: () => boolean;
};

export type ExplorerFsListen = (
  callback: (paths: string[]) => void,
) => Promise<() => void>;

type ExplorerFsListenerRegistration = {
  closed: boolean;
  ready: boolean;
  unlisten: (() => void) | null;
};

/**
 * Owns exactly one event listener and invalidates callbacks from registrations
 * that resolve after cleanup or Strict effect replay.
 */
export class ExplorerFsListenerAuthority {
  private current: ExplorerFsListenerRegistration | null = null;

  constructor(private readonly listen: ExplorerFsListen = listenFsChanged) {}

  open(callback: (paths: string[]) => void): ExplorerFsListenerHandle {
    this.close();
    const registration: ExplorerFsListenerRegistration = {
      closed: false,
      ready: false,
      unlisten: null,
    };
    this.current = registration;
    let listening: Promise<() => void>;
    try {
      listening = this.listen((paths) => {
        if (
          this.current === registration &&
          !registration.closed &&
          registration.ready
        ) {
          callback(paths);
        }
      });
    } catch (failure) {
      listening = Promise.reject(failure);
    }
    const ready = listening.then((unlisten) => {
      if (this.current === registration && !registration.closed) {
        registration.unlisten = unlisten;
        registration.ready = true;
      } else {
        unlisten();
      }
    });
    return {
      ready,
      isCurrent: () => this.current === registration && !registration.closed,
    };
  }

  close(): void {
    const registration = this.current;
    if (!registration) return;
    this.current = null;
    registration.closed = true;
    registration.unlisten?.();
    registration.unlisten = null;
  }
}

export function explorerChangedDirectories(
  paths: readonly string[],
  isLoadedOrInFlight: (path: string) => boolean,
): Set<string> {
  const directories = new Set<string>();
  for (const path of paths) {
    const parent = dirname(path);
    if (isLoadedOrInFlight(parent)) directories.add(parent);
    if (isLoadedOrInFlight(path)) directories.add(path);
  }
  return directories;
}

export async function runExplorerReadBarrier({
  listener,
  isCurrent,
  reconcile,
  read,
}: {
  listener: ExplorerFsListenerHandle;
  isCurrent: () => boolean;
  reconcile: () => Promise<void>;
  read: () => Promise<void>;
}): Promise<void> {
  await listener.ready;
  if (!isCurrent()) return;
  await reconcile();
  if (!isCurrent()) return;
  await read();
}

type ExplorerReadTarget = {
  scope: number;
  run: () => Promise<void>;
};

type ExplorerReadState = {
  scope: number;
  dirty: boolean;
  next: ExplorerReadTarget | null;
  worker: Promise<void>;
};

/**
 * Coalesces every path to one active read and at most one dirty follow-up.
 */
export class ExplorerReadAuthority<Path> {
  private readonly states = new Map<Path, ExplorerReadState>();

  request(path: Path, scope: number, run: () => Promise<void>): Promise<void> {
    const current = this.states.get(path);
    if (current) {
      if (current.scope !== scope) {
        current.next = { scope, run };
      }
      return current.worker;
    }

    const state: ExplorerReadState = {
      scope,
      dirty: false,
      next: null,
      worker: Promise.resolve(),
    };
    this.states.set(path, state);
    state.worker = this.drain(path, state, { scope, run });
    return state.worker;
  }

  markDirty(path: Path, scope: number): Promise<void> | null {
    const state = this.states.get(path);
    if (!state || state.scope !== scope) return null;
    state.dirty = true;
    return state.worker;
  }

  isActive(path: Path): boolean {
    return this.states.has(path);
  }

  clear(): void {
    for (const state of this.states.values()) {
      state.dirty = false;
      state.next = null;
    }
  }

  private async drain(
    path: Path,
    state: ExplorerReadState,
    initial: ExplorerReadTarget,
  ): Promise<void> {
    let target: ExplorerReadTarget | null = initial;
    try {
      while (target) {
        state.scope = target.scope;
        state.dirty = false;
        state.next = null;
        await target.run();
        target = state.next ?? (state.dirty ? target : null);
      }
    } finally {
      if (this.states.get(path) === state) this.states.delete(path);
    }
  }
}

export class ExplorerReadRequirementAuthority<Path> {
  private readonly required = new Map<Path, number>();

  add(path: Path, scope: number): void {
    this.required.set(path, scope);
  }

  delete(path: Path, scope: number): boolean {
    if (this.required.get(path) !== scope) return false;
    return this.required.delete(path);
  }

  paths(scope: number): Path[] {
    const paths: Path[] = [];
    for (const [path, requiredScope] of this.required) {
      if (requiredScope === scope) paths.push(path);
    }
    return paths;
  }

  clear(): void {
    this.required.clear();
  }
}

export type ExplorerRequestAuthority = {
  root: string | null;
  epoch: number;
  generation: number;
};

export function isExplorerRequestCurrent(
  request: ExplorerRequestAuthority,
  currentRoot: string | null,
  currentEpoch: number,
  currentGeneration: number | undefined,
): boolean {
  return (
    currentRoot === request.root &&
    currentEpoch === request.epoch &&
    currentGeneration === request.generation
  );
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
  /**
   * A folder below the root to open the tree at: every folder down to it
   * opens in place of the ones last open under this root, which are neither
   * recalled nor overwritten, so a browser used once to choose a folder
   * leaves the explorer's own as it was.
   */
  openAt?: string;
};

/** The folders from just below `root` down to `folder`, top first. */
function foldersDownTo(root: string, folder: string): string[] {
  if (!folder.startsWith(`${root}/`)) return [];
  const out: string[] = [];
  let at = root;
  for (const part of folder.slice(root.length + 1).split("/")) {
    if (part === "") continue;
    at = `${at}/${part}`;
    out.push(at);
  }
  return out;
}

export function useFileTree(rootPath: string | null, options?: Options) {
  const showHidden = usePreferencesStore((s) => s.showHidden);
  const showHiddenRef = useRef(showHidden);
  const gitDecorations = usePreferencesStore((s) => s.explorerGitDecorations);
  const gitDecorationsRef = useRef(gitDecorations);
  const workspace = useWorkspaceEnvStore((s) => s.env);
  const workspaceRef = useRef(cloneWorkspace(workspace));
  // Read when the root is set; a later change is a new browser's to make.
  const openAtRef = useRef(options?.openAt);
  openAtRef.current = options?.openAt;
  const [nodes, setNodes] = useState<TreeState>({});
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [error, setError] = useState<string | null>(null);
  const [pendingCreate, setPendingCreate] = useState<PendingCreate | null>(
    null,
  );
  const [renaming, setRenaming] = useState<string | null>(null);

  const expandedRef = useRef(expanded);
  const nodesRef = useRef(nodes);
  const watchAuthorityRef = useRef<ExplorerWatchAuthority | null>(null);
  if (!watchAuthorityRef.current) {
    watchAuthorityRef.current = new ExplorerWatchAuthority();
  }
  const watchAuthority = watchAuthorityRef.current;
  const fsListenerAuthorityRef = useRef<ExplorerFsListenerAuthority | null>(
    null,
  );
  if (!fsListenerAuthorityRef.current) {
    fsListenerAuthorityRef.current = new ExplorerFsListenerAuthority();
  }
  const fsListenerAuthority = fsListenerAuthorityRef.current;
  const fsListenerHandleRef = useRef<ExplorerFsListenerHandle | null>(null);
  const readAuthorityRef = useRef<ExplorerReadAuthority<string> | null>(null);
  if (!readAuthorityRef.current) {
    readAuthorityRef.current = new ExplorerReadAuthority();
  }
  const readAuthority = readAuthorityRef.current;
  const readRequirementsRef = useRef<ExplorerReadRequirementAuthority<string>>(
    new ExplorerReadRequirementAuthority(),
  );
  const readRequirements = readRequirementsRef.current;
  const watchMountedRef = useRef(false);
  const watchFailureRef = useRef<{
    root: string | null;
    epoch: number;
    message: string;
  } | null>(null);
  const watchFailureReporterRef = useRef<
    (failure: unknown, root: string | null, epoch: number) => void
  >(() => undefined);
  const skipExpansionWatchRef = useRef(false);
  /** The open folders the last expansion pass saw, to tell which just opened. */
  const openSeenRef = useRef<Set<string>>(expanded);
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
    workspaceRef.current = cloneWorkspace(workspace);
    rootEpochRef.current += 1;
    requestGenerationsRef.current.clear();
    inFlightGenerationsRef.current.clear();
    readAuthority.clear();
    readRequirements.clear();
    watchFailureRef.current = null;
    nodesRef.current = {};
    setError(null);
  }, [rootPath, workspace, readAuthority, readRequirements]);

  const withReadRequirements = useCallback(
    (paths: ReadonlySet<string>, scope: number): Set<string> => {
      const watched = new Set(paths);
      for (const path of readRequirements.paths(scope)) watched.add(path);
      return watched;
    },
    [readRequirements],
  );

  const readChildrenAttempt = useCallback(async (path: string) => {
    const requestRoot = rootPathRef.current;
    const requestEpoch = rootEpochRef.current;
    const requestWorkspace = cloneWorkspace(workspaceRef.current);
    const requestGeneration =
      (requestGenerationsRef.current.get(path) ?? 0) + 1;
    requestGenerationsRef.current.set(path, requestGeneration);
    inFlightGenerationsRef.current.set(path, requestGeneration);
    const requestAuthority = {
      root: requestRoot,
      epoch: requestEpoch,
      generation: requestGeneration,
    };
    const isCurrentRequest = () => {
      const failure = watchFailureRef.current;
      return (
        (!failure ||
          failure.root !== requestRoot ||
          failure.epoch !== requestEpoch) &&
        isExplorerRequestCurrent(
          requestAuthority,
          rootPathRef.current,
          rootEpochRef.current,
          requestGenerationsRef.current.get(path),
        )
      );
    };

    if (nodesRef.current[path]?.status !== "loaded") {
      if (isCurrentRequest()) {
        nodesRef.current = {
          ...nodesRef.current,
          [path]: { status: "loading" },
        };
      }
      setNodes((s) =>
        isCurrentRequest() ? { ...s, [path]: { status: "loading" } } : s,
      );
    }
    try {
      const entries = await invoke<DirEntry[]>("fs_read_dir", {
        path,
        showHidden: showHiddenRef.current,
        gitDecorations: gitDecorationsRef.current,
        workspace: requestWorkspace,
      });
      if (!isCurrentRequest()) return;

      const prev = nodesRef.current[path];
      if (prev?.status === "loaded" && sameDirListing(prev.entries, entries)) {
        return;
      }

      // A link may be a folder the person opened, so its open state is kept.
      const liveDirs = new Set(
        entries
          .filter((e) => e.kind === "dir" || e.kind === "symlink")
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
        ]);
        for (const k of candidates) {
          if (removedRoots.some((r) => isUnder(k, r))) dead.add(k);
        }
      }

      const withListing = (current: TreeState): TreeState => {
        const next: TreeState = {};
        for (const [key, value] of Object.entries(current)) {
          if (!dead.has(key)) next[key] = value;
        }
        next[path] = { status: "loaded", entries };
        return next;
      };
      nodesRef.current = withListing(nodesRef.current);
      setNodes((current) =>
        isCurrentRequest() ? withListing(current) : current,
      );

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
      const failureState: ChildrenState = {
        status: "error",
        message: String(e),
      };
      nodesRef.current = {
        ...nodesRef.current,
        [path]: failureState,
      };
      setNodes((s) =>
        isCurrentRequest()
          ? {
              ...s,
              [path]: failureState,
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

  const fetchChildren = useCallback(
    (path: string): Promise<void> => {
      const requestRoot = rootPathRef.current;
      const requestEpoch = rootEpochRef.current;
      if (
        !requestRoot ||
        !isUnder(path, requestRoot) ||
        watchFailureRef.current
      ) {
        return Promise.resolve();
      }

      const active = inFlightGenerationsRef.current.has(path)
        ? readAuthority.markDirty(path, requestEpoch)
        : null;
      if (active) {
        const generation = (requestGenerationsRef.current.get(path) ?? 0) + 1;
        requestGenerationsRef.current.set(path, generation);
        return active;
      }

      const listenerHandle = fsListenerHandleRef.current;
      const workspaceSnapshot = cloneWorkspace(workspaceRef.current);
      const scopeIsCurrent = () =>
        listenerHandle?.isCurrent() === true &&
        rootPathRef.current === requestRoot &&
        rootEpochRef.current === requestEpoch &&
        !watchFailureRef.current;
      if (!listenerHandle) {
        watchFailureReporterRef.current(
          new Error("filesystem event listener was not initialized"),
          requestRoot,
          requestEpoch,
        );
        return Promise.resolve();
      }

      readRequirements.add(path, requestEpoch);
      return readAuthority
        .request(path, requestEpoch, () =>
          runExplorerReadBarrier({
            listener: listenerHandle,
            isCurrent: scopeIsCurrent,
            reconcile: async () => {
              await watchAuthority.update(
                requestRoot,
                withReadRequirements(expandedRef.current, requestEpoch),
                workspaceSnapshot,
              );
            },
            read: () => readChildrenAttempt(path),
          }),
        )
        .catch((failure) => {
          if (listenerHandle.isCurrent()) {
            watchFailureReporterRef.current(failure, requestRoot, requestEpoch);
          }
        })
        .finally(async () => {
          if (!readRequirements.delete(path, requestEpoch)) return;
          if (!scopeIsCurrent()) return;
          try {
            await listenerHandle.ready;
            if (!scopeIsCurrent()) return;
            await watchAuthority.update(
              requestRoot,
              withReadRequirements(expandedRef.current, requestEpoch),
              workspaceSnapshot,
            );
          } catch (failure) {
            if (listenerHandle.isCurrent()) {
              watchFailureReporterRef.current(
                failure,
                requestRoot,
                requestEpoch,
              );
            }
          }
        });
    },
    [
      readAuthority,
      readChildrenAttempt,
      readRequirements,
      watchAuthority,
      withReadRequirements,
    ],
  );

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

  const handleFsChanged = useCallback(
    (paths: string[]) => {
      const directories = explorerChangedDirectories(paths, (path) => {
        return (
          nodesRef.current[path]?.status === "loaded" ||
          inFlightGenerationsRef.current.has(path)
        );
      });
      for (const path of directories) void fetchChildren(path);
    },
    [fetchChildren],
  );

  const reportWatchFailure = useCallback(
    (failure: unknown, requestRoot: string | null, requestEpoch: number) => {
      if (
        !watchMountedRef.current ||
        rootPathRef.current !== requestRoot ||
        rootEpochRef.current !== requestEpoch
      ) {
        return;
      }
      const message =
        failure instanceof Error
          ? failure.message
          : `filesystem watch failed: ${String(failure)}`;
      watchFailureRef.current = {
        root: requestRoot,
        epoch: requestEpoch,
        message,
      };
      for (const [path, generation] of requestGenerationsRef.current) {
        requestGenerationsRef.current.set(path, generation + 1);
      }
      inFlightGenerationsRef.current.clear();
      readAuthority.clear();
      readRequirements.clear();
      setError(message);
      if (requestRoot) {
        setNodes((current) => ({
          ...current,
          [requestRoot]: { status: "error", message },
        }));
      }
    },
    [readAuthority, readRequirements],
  );
  watchFailureReporterRef.current = reportWatchFailure;

  useEffect(() => {
    watchMountedRef.current = true;
    const listenerHandle = fsListenerAuthority.open(handleFsChanged);
    fsListenerHandleRef.current = listenerHandle;
    return () => {
      watchMountedRef.current = false;
      rootEpochRef.current += 1;
      requestGenerationsRef.current.clear();
      inFlightGenerationsRef.current.clear();
      readAuthority.clear();
      readRequirements.clear();
      if (fsListenerHandleRef.current === listenerHandle) {
        fsListenerHandleRef.current = null;
      }
      fsListenerAuthority.close();
      void watchAuthority.close().catch((failure) => {
        console.error("filesystem watch cleanup failed:", failure);
      });
    };
  }, [
    fsListenerAuthority,
    handleFsChanged,
    readAuthority,
    readRequirements,
    watchAuthority,
  ]);

  // Root/workspace changes rotate the immutable owner. Reads begin only after
  // the root and restored expansions have acknowledged their watch leases.
  useEffect(() => {
    const requestEpoch = rootEpochRef.current;
    const workspaceSnapshot = cloneWorkspace(workspace);
    const listenerHandle = fsListenerHandleRef.current;
    const scopeIsCurrent = () =>
      listenerHandle?.isCurrent() === true &&
      rootPathRef.current === rootPath &&
      rootEpochRef.current === requestEpoch;
    skipExpansionWatchRef.current = true;
    if (!rootPath) {
      setNodes({});
      const emptyExpanded = new Set<string>();
      expandedRef.current = emptyExpanded;
      setExpanded(emptyExpanded);
      setPendingCreate(null);
      setRenaming(null);
      if (!listenerHandle) {
        reportWatchFailure(
          new Error("filesystem event listener was not initialized"),
          rootPath,
          requestEpoch,
        );
        return;
      }
      void listenerHandle.ready
        .then(() =>
          scopeIsCurrent()
            ? watchAuthority.update(null, new Set<string>(), workspaceSnapshot)
            : undefined,
        )
        .catch((failure) => {
          if (listenerHandle.isCurrent()) {
            reportWatchFailure(failure, rootPath, requestEpoch);
          }
        });
      return;
    }
    setPendingCreate(null);
    setRenaming(null);

    const openAt = openAtRef.current;
    const restored =
      openAt === undefined
        ? recallExpansion(rootPath)
        : foldersDownTo(rootPath, openAt);
    const restoredSet = new Set(restored);
    expandedRef.current = restoredSet;
    setExpanded(restoredSet);
    setNodes({});

    if (!listenerHandle) {
      reportWatchFailure(
        new Error("filesystem event listener was not initialized"),
        rootPath,
        requestEpoch,
      );
      return;
    }

    void listenerHandle.ready
      .then(() =>
        scopeIsCurrent()
          ? watchAuthority
              .update(
                rootPath,
                withReadRequirements(restoredSet, requestEpoch),
                workspaceSnapshot,
              )
              .then(() => true)
          : false,
      )
      .then(() => {
        if (!scopeIsCurrent() || watchFailureRef.current) {
          return;
        }
        void fetchChildren(rootPath);
        for (const path of restored) void fetchChildren(path);
      })
      .catch((failure) => {
        if (listenerHandle.isCurrent()) {
          reportWatchFailure(failure, rootPath, requestEpoch);
        }
      });

    return () => {
      if (openAt === undefined) {
        rememberExpansion(rootPath, expandedRef.current);
      }
    };
  }, [
    rootPath,
    workspace,
    fetchChildren,
    reportWatchFailure,
    watchAuthority,
    withReadRequirements,
  ]);

  // Expansion reads follow their lease acknowledgement. The first effect for a
  // new scope is skipped because the root lifecycle already reconciled the
  // restored expansion snapshot.
  useEffect(() => {
    // A folded folder holds no watch lease, so what changed in it while folded
    // was never heard: a folder that just opened is read again, cached or not.
    const seen = openSeenRef.current;
    const opened = new Set([...expanded].filter((p) => !seen.has(p)));
    openSeenRef.current = expanded;
    if (skipExpansionWatchRef.current) {
      skipExpansionWatchRef.current = false;
      return;
    }
    if (!rootPath) return;
    const requestEpoch = rootEpochRef.current;
    const listenerHandle = fsListenerHandleRef.current;
    if (!listenerHandle) {
      reportWatchFailure(
        new Error("filesystem event listener was not initialized"),
        rootPath,
        requestEpoch,
      );
      return;
    }
    const scopeIsCurrent = () =>
      listenerHandle.isCurrent() &&
      rootPathRef.current === rootPath &&
      rootEpochRef.current === requestEpoch;
    void listenerHandle.ready
      .then(() =>
        scopeIsCurrent()
          ? watchAuthority
              .update(
                rootPath,
                withReadRequirements(expanded, requestEpoch),
                cloneWorkspace(workspace),
              )
              .then(() => true)
          : false,
      )
      .then(() => {
        if (!scopeIsCurrent() || watchFailureRef.current) {
          return;
        }
        for (const path of expanded) {
          if (
            isUnder(path, rootPath) &&
            (!nodesRef.current[path] || opened.has(path)) &&
            !inFlightGenerationsRef.current.has(path)
          ) {
            void fetchChildren(path);
          }
        }
      })
      .catch((failure) => {
        if (listenerHandle.isCurrent()) {
          reportWatchFailure(failure, rootPath, requestEpoch);
        }
      });
  }, [
    rootPath,
    expanded,
    workspace,
    fetchChildren,
    reportWatchFailure,
    watchAuthority,
    withReadRequirements,
  ]);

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

  const toggle = useCallback((path: string) => {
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
    }
  }, []);

  const expand = useCallback((path: string) => {
    if (expandedRef.current.has(path)) return;
    setExpanded((curr) => {
      const next = new Set(curr);
      next.add(path);
      return next;
    });
  }, []);

  /** Closes a folder and every folder open inside it. */
  const collapse = useCallback((path: string) => {
    setExpanded((curr) => {
      const next = new Set<string>();
      for (const open of curr) if (!isUnder(open, path)) next.add(open);
      return next.size === curr.size ? curr : next;
    });
  }, []);

  /** Settles once the read has published, so a caller can act on its result. */
  const refresh = useCallback(
    (path: string): Promise<void> => fetchChildren(path),
    [fetchChildren],
  );

  /**
   * Whether the latest listing of the folder above still holds this folder.
   * Read from the listing as it is published, not from the last render, so it
   * answers right after a `refresh` of that folder settles.
   */
  const isListedDir = useCallback((path: string): boolean => {
    const parent = nodesRef.current[dirname(path)];
    if (parent?.status !== "loaded") return false;
    const name = path.slice(path.lastIndexOf("/") + 1);
    return parent.entries.some((e) => e.kind === "dir" && e.name === name);
  }, []);

  // --- mutations ---

  const beginCreate = useCallback(
    (parentPath: string, kind: "file" | "dir") => {
      setRenaming(null);
      setPendingCreate({ parentPath, kind });
      // Ensure the parent is expanded so the input row is visible.
      if (rootPath && parentPath !== rootPath) {
        const alreadyExpanded = expandedRef.current.has(parentPath);
        setExpanded((curr) => {
          if (curr.has(parentPath)) return curr;
          const next = new Set(curr);
          next.add(parentPath);
          return next;
        });
        if (alreadyExpanded && !nodesRef.current[parentPath]) {
          void fetchChildren(parentPath);
        }
      } else if (!nodesRef.current[parentPath]) {
        void fetchChildren(parentPath);
      }
    },
    [rootPath, fetchChildren],
  );

  const cancelCreate = useCallback(() => setPendingCreate(null), []);

  const commitCreate = useCallback(
    async (name: string) => {
      if (!pendingCreate) return;
      const mutationRoot = rootPathRef.current;
      const mutationEpoch = rootEpochRef.current;
      const mutationWorkspace = cloneWorkspace(workspaceRef.current);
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
        await invoke(cmd, { path, workspace: mutationWorkspace });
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
      const mutationWorkspace = cloneWorkspace(workspaceRef.current);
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
          workspace: mutationWorkspace,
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
      const mutationWorkspace = cloneWorkspace(workspaceRef.current);
      const isCurrentMutation = () =>
        rootPathRef.current === mutationRoot &&
        rootEpochRef.current === mutationEpoch;
      try {
        await invoke("fs_delete", { path, workspace: mutationWorkspace });
        if (!isCurrentMutation()) return;
        options?.onPathDeleted?.(path);
        await fetchChildren(dirname(path));
      } catch (e) {
        if (isCurrentMutation()) console.error("fs_delete failed:", e);
      }
    },
    [fetchChildren, options],
  );

  /**
   * Moves `from` into `toDir`, keeping its name. Says what happened, so the
   * caller can tell the person a move that did not happen and offer to undo
   * one that did.
   */
  const movePath = useCallback(
    async (from: string, toDir: string): Promise<MoveOutcome> => {
      const mutationRoot = rootPathRef.current;
      const mutationEpoch = rootEpochRef.current;
      const mutationWorkspace = cloneWorkspace(workspaceRef.current);
      const isCurrentMutation = () =>
        rootPathRef.current === mutationRoot &&
        rootEpochRef.current === mutationEpoch;
      const name = from.slice(from.lastIndexOf("/") + 1);
      const to = joinPath(toDir, name);
      if (to === from) {
        return { moved: false, reason: `${name} is already in ${toDir}.` };
      }
      const target = nodesRef.current[toDir];
      if (
        target?.status === "loaded" &&
        target.entries.some((e) => e.name === name)
      ) {
        return {
          moved: false,
          reason: `${toDir} already has something called ${name}.`,
        };
      }
      try {
        await invoke("fs_rename", {
          from,
          to,
          workspace: mutationWorkspace,
        });
      } catch (e) {
        console.error("fs_rename (move) failed:", e);
        return { moved: false, reason: String(e) };
      }
      if (isCurrentMutation()) {
        options?.onPathRenamed?.(from, to);
        await Promise.all([fetchChildren(dirname(from)), fetchChildren(toDir)]);
      }
      return { moved: true, from, to };
    },
    [fetchChildren, options],
  );

  /**
   * Whether the link at `path` leads to a folder. A listing never follows a
   * link, so this is asked only when the person opens one.
   */
  const linkIsDir = useCallback(async (path: string) => {
    const stat = await invoke<{ is_dir: boolean }>("fs_stat", {
      path,
      workspace: cloneWorkspace(workspaceRef.current),
    });
    return stat.is_dir;
  }, []);

  return {
    nodes,
    expanded,
    error,
    pendingCreate,
    renaming,
    toggle,
    linkIsDir,
    expand,
    collapse,
    refresh,
    isListedDir,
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
