import type {
  GitPanelSnapshot,
  GitPushResult,
  GitRepoInfo,
  GitStatusSnapshot,
} from "@/modules/ai/lib/native";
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
  useMemo,
  useRef,
  useState,
} from "react";

const AUTO_FETCH_THROTTLE_MS = 5 * 60_000;
const AUTO_FETCH_LRU_LIMIT = 16;
const FOCUS_REFRESH_MIN_INTERVAL_MS = 1500;
// Skip the context-change refetch when the data is this fresh and the new path
// is still inside the loaded repo (cd-within-repo produces identical status).
const SC_STATUS_TTL_MS = 2000;

export type SourceControlRefreshMode = "auto" | "always" | "never";
export type SourceControlRemoteAction = "fetch" | "pull" | "push";
export type SourceControlRemoteActionMode =
  | "contextual"
  | SourceControlRemoteAction;

export type SourceControlRemoteActionResult = {
  ok: boolean;
  action: SourceControlRemoteAction | null;
  error?: string;
  blocked?: "diverged" | "missing-upstream" | "no-repo";
};

export type SourceControlWorkspaceSnapshot = Readonly<{
  env: WorkspaceEnv;
  key: string;
}>;

export type SourceControlSummary = {
  workspace: SourceControlWorkspaceSnapshot;
  repo: GitRepoInfo | null;
  status: GitStatusSnapshot | null;
  changedCount: number;
  upstream: string | null;
  ahead: number;
  behind: number;
  hasRepo: boolean;
  isLoading: boolean;
  localError: string | null;
  busyAction: SourceControlRemoteAction | null;
  lastRemoteError: string | null;
  applyStatus: (
    updater: (status: GitStatusSnapshot) => GitStatusSnapshot,
  ) => void;
  refresh: (options?: { remote?: SourceControlRefreshMode }) => Promise<void>;
  runRemoteAction: (
    mode?: SourceControlRemoteActionMode,
  ) => Promise<SourceControlRemoteActionResult>;
};

export type SourceControlRemoteIndicator = {
  visible: boolean;
  label: string;
  title: string;
  disabled: boolean;
  action: SourceControlRemoteAction | null;
};

type SourceControlSummaryState = {
  workspace: SourceControlWorkspaceSnapshot;
  repo: GitRepoInfo | null;
  status: GitStatusSnapshot | null;
  hasRepo: boolean;
  isLoading: boolean;
  localError: string | null;
  busyAction: SourceControlRemoteAction | null;
  lastRemoteError: string | null;
};

type RefreshRequest = Readonly<{
  id: number;
  workspace: SourceControlWorkspaceSnapshot;
}>;

/** Invoke a Git command against the operation's immutable workspace snapshot. */
function invokeGit<T>(
  command: string,
  workspace: SourceControlWorkspaceSnapshot,
  args: Record<string, unknown>,
): Promise<T> {
  return invoke<T>(command, { ...args, workspace: workspace.env });
}

/** True only while a refresh still owns both request and workspace identity. */
function isCurrentRefresh(
  request: RefreshRequest,
  requestId: number,
  workspace: SourceControlWorkspaceSnapshot,
): boolean {
  return request.id === requestId && request.workspace === workspace;
}

function normalizeError(error: unknown): string {
  if (typeof error === "string") return error;
  if (error && typeof error === "object" && "message" in error) {
    const message = (error as { message?: unknown }).message;
    if (typeof message === "string") return message;
  }
  return "Unknown source control error";
}

function getContextualAction(
  status: GitStatusSnapshot | null,
): SourceControlRemoteAction | null {
  if (!status?.upstream) return null;
  if (status.ahead > 0 && status.behind > 0) return null;
  if (status.behind > 0) return "pull";
  if (status.ahead > 0) return "push";
  return "fetch";
}

export function getSourceControlRemoteIndicator(
  summary: Pick<
    SourceControlSummary,
    "hasRepo" | "upstream" | "ahead" | "behind" | "busyAction"
  >,
): SourceControlRemoteIndicator {
  if (!summary.hasRepo || !summary.upstream) {
    return {
      visible: false,
      label: "",
      title: "",
      disabled: true,
      action: null,
    };
  }
  if (summary.ahead > 0 && summary.behind > 0) {
    return {
      visible: true,
      label: `↑${summary.ahead} ↓${summary.behind}`,
      title:
        "Branch has diverged from upstream. Use Source Control or the terminal to resolve it.",
      disabled: true,
      action: null,
    };
  }
  if (summary.behind > 0) {
    return {
      visible: true,
      label: `↓${summary.behind}`,
      title: `Pull ${summary.behind} remote ${
        summary.behind === 1 ? "commit" : "commits"
      } with fast-forward only.`,
      disabled: summary.busyAction !== null,
      action: "pull",
    };
  }
  if (summary.ahead > 0) {
    return {
      visible: true,
      label: `↑${summary.ahead}`,
      title: `Push ${summary.ahead} local ${
        summary.ahead === 1 ? "commit" : "commits"
      }.`,
      disabled: summary.busyAction !== null,
      action: "push",
    };
  }
  return {
    visible: true,
    label: "Sync",
    title: "Fetch remote updates.",
    disabled: summary.busyAction !== null,
    action: "fetch",
  };
}

function touchAutoFetch(map: Map<string, number>, key: string): void {
  map.delete(key);
  map.set(key, Date.now());
  while (map.size > AUTO_FETCH_LRU_LIMIT) {
    const oldest = map.keys().next().value;
    if (oldest === undefined) break;
    map.delete(oldest);
  }
}

export function useSourceControl(
  contextPath: string | null,
  enabled: boolean = true,
): SourceControlSummary {
  const workspaceEnv = useWorkspaceEnvStore((s) => s.env);
  const workspace = useMemo<SourceControlWorkspaceSnapshot>(
    () => ({
      env: workspaceEnv,
      key: workspaceScopeKey(workspaceEnv),
    }),
    [workspaceEnv],
  );
  const [state, setState] = useState<SourceControlSummaryState>({
    workspace,
    repo: null,
    status: null,
    hasRepo: false,
    isLoading: false,
    localError: null,
    busyAction: null,
    lastRemoteError: null,
  });
  const stateRef = useRef(state);
  const workspaceRef = useRef(workspace);
  const requestIdRef = useRef(0);
  const remoteRequestIdRef = useRef(0);
  const inflightRef = useRef<Promise<void> | null>(null);
  const inflightModeRef = useRef<SourceControlRefreshMode>("never");
  const autoFetchByRepoRef = useRef(new Map<string, number>());
  const enabledRef = useRef(enabled);
  const lastRefreshAtRef = useRef(0);

  useLayoutEffect(() => {
    stateRef.current = state;
  }, [state]);

  useEffect(() => {
    enabledRef.current = enabled;
  }, [enabled]);

  useLayoutEffect(() => {
    workspaceRef.current = workspace;
    requestIdRef.current++;
    remoteRequestIdRef.current++;
    inflightRef.current = null;
    inflightModeRef.current = "never";
    autoFetchByRepoRef.current.clear();
    setState({
      workspace,
      repo: null,
      status: null,
      hasRepo: false,
      isLoading: false,
      localError: null,
      busyAction: null,
      lastRemoteError: null,
    });
  }, [workspace]);

  const applyStatus = useCallback(
    (updater: (status: GitStatusSnapshot) => GitStatusSnapshot) => {
      setState((current) => {
        if (!current.status) return current;
        const next = updater(current.status);
        if (next === current.status) return current;
        return { ...current, status: next };
      });
    },
    [],
  );

  const doRefresh = useCallback(
    async (remoteMode: SourceControlRefreshMode): Promise<void> => {
      if (!enabledRef.current) return;
      const request: RefreshRequest = {
        id: ++requestIdRef.current,
        workspace: workspaceRef.current,
      };
      const requestIsCurrent = () =>
        isCurrentRefresh(request, requestIdRef.current, workspaceRef.current);

      if (!contextPath) {
        setState({
          workspace: request.workspace,
          repo: null,
          status: null,
          hasRepo: false,
          isLoading: false,
          localError: null,
          busyAction: null,
          lastRemoteError: null,
        });
        return;
      }

      const activeRoot = stateRef.current.repo?.repoRoot ?? null;
      const reusableRoot =
        activeRoot &&
        (contextPath === activeRoot || contextPath.startsWith(`${activeRoot}/`))
          ? activeRoot
          : undefined;

      setState((current) => ({
        ...current,
        isLoading: true,
        localError: null,
      }));

      try {
        let repo: GitRepoInfo | null;
        let status: GitStatusSnapshot | null;

        if (reusableRoot) {
          try {
            repo = stateRef.current.repo ?? null;
            status = await invokeGit<GitStatusSnapshot>(
              "git_status",
              request.workspace,
              { repoRoot: reusableRoot },
            );
            if (!requestIsCurrent()) return;
            if (!repo || repo.repoRoot !== reusableRoot) {
              repo = {
                repoRoot: reusableRoot,
                branch: status.branch,
                upstream: status.upstream,
                isDetached: status.isDetached,
              };
            }
          } catch {
            if (!requestIsCurrent()) return;
            const snapshot = await invokeGit<GitPanelSnapshot>(
              "git_panel_snapshot",
              request.workspace,
              { cwd: contextPath },
            );
            if (!requestIsCurrent()) return;
            if (!snapshot.repo) {
              setState((current) => ({
                ...current,
                repo: null,
                status: null,
                hasRepo: false,
                isLoading: false,
                localError: null,
              }));
              return;
            }
            repo = snapshot.repo;
            status = snapshot.status ?? null;
          }
        } else {
          const snapshot = await invokeGit<GitPanelSnapshot>(
            "git_panel_snapshot",
            request.workspace,
            { cwd: contextPath },
          );
          if (!requestIsCurrent()) return;
          if (!snapshot.repo) {
            setState((current) => ({
              ...current,
              repo: null,
              status: null,
              hasRepo: false,
              isLoading: false,
              localError: null,
            }));
            return;
          }
          repo = snapshot.repo;
          status = snapshot.status ?? null;
        }

        if (!repo) {
          setState((current) => ({
            ...current,
            repo: null,
            status: null,
            hasRepo: false,
            isLoading: false,
            localError: null,
          }));
          return;
        }

        let nextRemoteError = stateRef.current.lastRemoteError;
        const autoFetchKey = `${request.workspace.key}:${repo.repoRoot}`;
        const shouldAutoFetch =
          repo.upstream &&
          remoteMode !== "never" &&
          (remoteMode === "always" ||
            Date.now() - (autoFetchByRepoRef.current.get(autoFetchKey) ?? 0) >=
              AUTO_FETCH_THROTTLE_MS);

        if (shouldAutoFetch) {
          try {
            await invokeGit<void>("git_fetch", request.workspace, {
              repoRoot: repo.repoRoot,
            });
            if (!requestIsCurrent()) return;
            touchAutoFetch(autoFetchByRepoRef.current, autoFetchKey);
            nextRemoteError = null;
            status = await invokeGit<GitStatusSnapshot>(
              "git_status",
              request.workspace,
              { repoRoot: repo.repoRoot },
            );
            if (!requestIsCurrent()) return;
          } catch (error) {
            if (!requestIsCurrent()) return;
            nextRemoteError = normalizeError(error);
          }
        }

        if (!requestIsCurrent()) return;
        setState((current) => ({
          ...current,
          workspace: request.workspace,
          repo,
          status,
          hasRepo: true,
          isLoading: false,
          localError: null,
          lastRemoteError: nextRemoteError,
        }));
      } catch (error) {
        if (!requestIsCurrent()) return;
        setState((current) => ({
          ...current,
          workspace: request.workspace,
          repo: null,
          hasRepo: false,
          status: null,
          isLoading: false,
          localError: normalizeError(error),
        }));
      } finally {
        if (requestIsCurrent()) {
          lastRefreshAtRef.current = Date.now();
        }
      }
    },
    [contextPath],
  );

  const refresh = useCallback(
    async (options?: { remote?: SourceControlRefreshMode }) => {
      const remoteMode = options?.remote ?? "never";
      const inflight = inflightRef.current;
      if (inflight) {
        const cur = inflightModeRef.current;
        const upgrade =
          (cur === "never" && remoteMode !== "never") ||
          (cur === "auto" && remoteMode === "always");
        if (!upgrade) return inflight;
      }
      inflightModeRef.current = remoteMode;
      const run = doRefresh(remoteMode).finally(() => {
        if (inflightRef.current === run) {
          inflightRef.current = null;
          inflightModeRef.current = "never";
        }
      });
      inflightRef.current = run;
      return run;
    },
    [doRefresh],
  );

  const runRemoteAction = useCallback(
    async (
      mode: SourceControlRemoteActionMode = "contextual",
    ): Promise<SourceControlRemoteActionResult> => {
      const { repo, status } = stateRef.current;
      if (!repo || !status) {
        return { ok: false, action: null, blocked: "no-repo" };
      }
      if (!status.upstream) {
        return { ok: false, action: null, blocked: "missing-upstream" };
      }

      const action = mode === "contextual" ? getContextualAction(status) : mode;
      if (!action) {
        return { ok: false, action: null, blocked: "diverged" };
      }

      const workspaceSnapshot = workspaceRef.current;
      const remoteRequestId = ++remoteRequestIdRef.current;
      const requestIsCurrent = () =>
        remoteRequestId === remoteRequestIdRef.current &&
        workspaceSnapshot === workspaceRef.current;
      setState((current) => ({ ...current, busyAction: action }));

      try {
        if (action === "fetch") {
          await invokeGit<void>("git_fetch", workspaceSnapshot, {
            repoRoot: repo.repoRoot,
          });
          if (!requestIsCurrent()) return { ok: false, action };
          touchAutoFetch(
            autoFetchByRepoRef.current,
            `${workspaceSnapshot.key}:${repo.repoRoot}`,
          );
        } else if (action === "pull") {
          await invokeGit<void>("git_fetch", workspaceSnapshot, {
            repoRoot: repo.repoRoot,
          });
          if (!requestIsCurrent()) return { ok: false, action };
          touchAutoFetch(
            autoFetchByRepoRef.current,
            `${workspaceSnapshot.key}:${repo.repoRoot}`,
          );
          await invokeGit<void>("git_pull_ff_only", workspaceSnapshot, {
            repoRoot: repo.repoRoot,
          });
        } else {
          await invokeGit<GitPushResult>("git_push", workspaceSnapshot, {
            repoRoot: repo.repoRoot,
          });
        }
        if (!requestIsCurrent()) return { ok: false, action };
        setState((current) => ({ ...current, lastRemoteError: null }));
        await refresh({ remote: "never" });
        if (!requestIsCurrent()) return { ok: false, action };
        return { ok: true, action };
      } catch (error) {
        const message = normalizeError(error);
        if (!requestIsCurrent()) return { ok: false, action };
        setState((current) => ({ ...current, lastRemoteError: message }));
        await refresh({ remote: "never" }).catch(() => {});
        if (!requestIsCurrent()) return { ok: false, action };
        return { ok: false, action, error: message };
      } finally {
        if (requestIsCurrent()) {
          setState((current) => ({ ...current, busyAction: null }));
        }
      }
    },
    [refresh],
  );

  useEffect(() => {
    if (!enabled) {
      requestIdRef.current++;
      remoteRequestIdRef.current++;
      setState({
        workspace: workspaceRef.current,
        repo: null,
        status: null,
        hasRepo: false,
        isLoading: false,
        localError: null,
        busyAction: null,
        lastRemoteError: null,
      });
      return;
    }
    const scheduledWorkspace = workspace;
    setState((current) => ({ ...current, lastRemoteError: null }));
    const run = () => {
      if (scheduledWorkspace !== workspaceRef.current) return;
      const root = stateRef.current.repo?.repoRoot;
      const sameRepo =
        !!root &&
        !!contextPath &&
        (contextPath === root || contextPath.startsWith(`${root}/`));
      const fresh = Date.now() - lastRefreshAtRef.current < SC_STATUS_TTL_MS;
      if (fresh && sameRepo && stateRef.current.hasRepo) return;
      void refresh({ remote: "never" });
    };
    const idle =
      typeof window.requestIdleCallback === "function"
        ? window.requestIdleCallback(run, { timeout: 600 })
        : (window.setTimeout(run, 0) as unknown as number);
    return () => {
      if (typeof window.cancelIdleCallback === "function") {
        try {
          window.cancelIdleCallback(idle as number);
        } catch {
          /* noop */
        }
      } else {
        window.clearTimeout(idle as number);
      }
    };
  }, [refresh, contextPath, enabled, workspace]);

  useEffect(() => {
    if (!enabled) return;
    let timer = 0;
    const onFocus = () => {
      if (timer) window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        timer = 0;
        const elapsed = Date.now() - lastRefreshAtRef.current;
        if (elapsed < FOCUS_REFRESH_MIN_INTERVAL_MS) return;
        void refresh({ remote: "never" });
      }, 400);
    };
    window.addEventListener("focus", onFocus);
    return () => {
      window.removeEventListener("focus", onFocus);
      if (timer) window.clearTimeout(timer);
    };
  }, [refresh, enabled]);

  return useMemo<SourceControlSummary>(() => {
    const authorityMatches = state.workspace.key === workspace.key;
    const repo = authorityMatches ? state.repo : null;
    const status = authorityMatches ? state.status : null;
    return {
      workspace,
      repo,
      status,
      changedCount: status?.changedFiles.length ?? 0,
      upstream: status?.upstream ?? repo?.upstream ?? null,
      ahead: status?.ahead ?? 0,
      behind: status?.behind ?? 0,
      hasRepo: authorityMatches && state.hasRepo,
      isLoading: authorityMatches && state.isLoading,
      localError: authorityMatches ? state.localError : null,
      busyAction: authorityMatches ? state.busyAction : null,
      lastRemoteError: authorityMatches ? state.lastRemoteError : null,
      applyStatus,
      refresh,
      runRemoteAction,
    };
  }, [state, workspace, applyStatus, refresh, runRemoteAction]);
}
