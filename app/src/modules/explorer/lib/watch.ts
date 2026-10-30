import { currentWorkspaceEnv, type WorkspaceEnv } from "@/modules/workspace";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";

const FS_CHANGED_EVENT = "fs:changed";
const MAX_LEASE_BATCH = 256;
const WATCH_LEASE_STATUSES: readonly WatchLeaseStatus[] = [
  "accepted",
  "policy-ignored",
  "retryable",
  "terminal",
];

type FsChangedPayload = { paths: string[] };

export type WatchLeaseStatus =
  | "accepted"
  | "policy-ignored"
  | "retryable"
  | "terminal";

export type WatchLeaseAcquire = {
  requestId: string;
  leaseId: string;
  path: string;
};

export type WatchLeaseRelease = {
  leaseId: string;
};

export type WatchLeaseOutcome = {
  requestId: string | null;
  leaseId: string | null;
  status: WatchLeaseStatus;
  canonical: string | null;
  message: string | null;
};

export type WatchLeaseResponse = {
  outcomes: WatchLeaseOutcome[];
};

export type WatchLeaseAddWire = {
  owner: string;
  leaseRequests: WatchLeaseAcquire[];
  workspace: WorkspaceEnv;
};

export type WatchLeaseReleaseWire = {
  owner: string;
  leaseReleases: WatchLeaseRelease[];
  workspace: WorkspaceEnv;
};

export type WatchLeaseCloseWire = {
  owner: string;
  closeOwner: true;
  workspace: WorkspaceEnv;
};

export type WatchLeaseTransport = {
  acquire: (wire: WatchLeaseAddWire) => Promise<WatchLeaseResponse>;
  release: (
    wire: WatchLeaseReleaseWire | WatchLeaseCloseWire,
  ) => Promise<WatchLeaseResponse>;
};

export type WatchLeaseSessionOptions = {
  transport?: WatchLeaseTransport;
  retry?: () => Promise<void>;
  randomUUID?: () => string;
  beforeWorkerSettles?: () => void | Promise<void>;
};

type LeaseIdentity<Path extends string> = {
  path: Path;
  requestId: string;
  leaseId: string;
  attempted: boolean;
};

const invokeWatchLeaseTransport: WatchLeaseTransport = {
  acquire: (wire) => invoke<WatchLeaseResponse>("fs_watch_add", wire),
  release: (wire) => invoke<WatchLeaseResponse>("fs_watch_remove", wire),
};

const retryWatchLeaseOperation = () =>
  new Promise<void>((resolve) => setTimeout(resolve, 100));

function cloneWorkspace(workspace: WorkspaceEnv): WorkspaceEnv {
  return workspace.kind === "wsl"
    ? { kind: "wsl", distro: workspace.distro }
    : { kind: "local" };
}

function isNullableString(value: unknown): value is string | null {
  return value === null || typeof value === "string";
}

function isWatchLeaseOutcome(value: unknown): value is WatchLeaseOutcome {
  if (!value || typeof value !== "object") return false;
  const outcome = value as Partial<WatchLeaseOutcome>;
  return (
    isNullableString(outcome.requestId) &&
    isNullableString(outcome.leaseId) &&
    typeof outcome.status === "string" &&
    WATCH_LEASE_STATUSES.includes(outcome.status as WatchLeaseStatus) &&
    isNullableString(outcome.canonical) &&
    isNullableString(outcome.message)
  );
}

function outcomeMap<Path extends string>(
  response: WatchLeaseResponse,
  expected: readonly LeaseIdentity<Path>[],
  includeRequestId: boolean,
): Map<string, WatchLeaseOutcome> {
  if (
    !Array.isArray(response.outcomes) ||
    response.outcomes.length !== expected.length
  ) {
    throw new Error(
      "filesystem watch response did not match the request batch",
    );
  }
  const expectedByLease = new Map(expected.map((item) => [item.leaseId, item]));
  const outcomes = new Map<string, WatchLeaseOutcome>();
  for (const outcome of response.outcomes) {
    if (
      !isWatchLeaseOutcome(outcome) ||
      typeof outcome.leaseId !== "string" ||
      !expectedByLease.has(outcome.leaseId) ||
      outcomes.has(outcome.leaseId) ||
      (includeRequestId &&
        outcome.requestId !==
          expectedByLease.get(outcome.leaseId)?.requestId) ||
      (!includeRequestId && outcome.requestId !== null) ||
      (includeRequestId &&
        outcome.status === "accepted" &&
        typeof outcome.canonical !== "string")
    ) {
      throw new Error(
        "filesystem watch response contained an unknown lease identity",
      );
    }
    outcomes.set(outcome.leaseId, outcome);
  }
  return outcomes;
}

/**
 * One terminally-owned filesystem-watch authority.
 *
 * The workspace and owner are immutable for the lifetime of the session. A
 * request identity remains stable across ambiguous/retryable IPC attempts; a
 * superseded ambiguous acquire is cancelled with that same lease identity.
 */
export class WatchLeaseSession<Path extends string = string> {
  private readonly workspace: WorkspaceEnv;
  private readonly owner: string;
  private readonly transport: WatchLeaseTransport;
  private readonly retry: () => Promise<void>;
  private readonly randomUUID: () => string;
  private readonly beforeWorkerSettles?: () => void | Promise<void>;
  private desired = new Set<Path>();
  private readonly active = new Map<Path, LeaseIdentity<Path>>();
  private readonly pending = new Map<Path, LeaseIdentity<Path>>();
  private readonly releasing = new Map<string, LeaseIdentity<Path>>();
  private readonly inactive = new Set<Path>();
  private readonly terminalLeaseIds = new Set<string>();
  private drainPromise: Promise<void> | null = null;
  private closePromise: Promise<void> | null = null;
  private workVersion = 0;
  private terminalFailure: Error | null = null;
  private terminal = false;
  private closing = false;
  private closed = false;

  constructor(workspace: WorkspaceEnv, options: WatchLeaseSessionOptions = {}) {
    this.workspace = cloneWorkspace(workspace);
    this.transport = options.transport ?? invokeWatchLeaseTransport;
    this.retry = options.retry ?? retryWatchLeaseOperation;
    this.randomUUID = options.randomUUID ?? (() => crypto.randomUUID());
    this.beforeWorkerSettles = options.beforeWorkerSettles;
    this.owner = `explorer:${this.randomUUID()}`;
  }

  ownerId(): string {
    return this.owner;
  }

  workspaceEnv(): WorkspaceEnv {
    return cloneWorkspace(this.workspace);
  }

  activePaths(): ReadonlySet<Path> {
    return new Set(this.active.keys());
  }

  reconcile(paths: Iterable<Path>): Promise<void> {
    if (this.terminalFailure) {
      return Promise.reject(this.terminalFailure);
    }
    if (this.closing || this.closed) {
      return Promise.reject(new Error("filesystem watch owner is closed"));
    }
    const next = new Set(paths);
    for (const path of this.inactive) {
      if (!next.has(path)) this.inactive.delete(path);
    }
    this.desired = next;
    this.workVersion += 1;
    return this.ensureDrain();
  }

  close(): Promise<void> {
    if (this.closePromise) return this.closePromise;
    if (this.terminalFailure && this.terminal) {
      return Promise.reject(this.terminalFailure);
    }
    this.closing = true;
    this.desired.clear();
    this.inactive.clear();
    this.workVersion += 1;
    this.closePromise = this.ensureDrain();
    return this.closePromise;
  }

  private ensureDrain(): Promise<void> {
    if (!this.drainPromise) {
      this.drainPromise = this.runDrainWorker();
    }
    return this.drainPromise;
  }

  private async runDrainWorker(): Promise<void> {
    let detached = false;
    try {
      for (;;) {
        const version = this.workVersion;
        await this.drain();
        if (version !== this.workVersion && !this.closed) continue;
        this.drainPromise = null;
        detached = true;
        await this.beforeWorkerSettles?.();
        return;
      }
    } catch (error) {
      if (!detached) this.drainPromise = null;
      throw error;
    }
  }

  private releaseCandidates(): LeaseIdentity<Path>[] {
    const candidates = new Map<string, LeaseIdentity<Path>>();
    for (const identity of this.releasing.values()) {
      if (!this.terminalLeaseIds.has(identity.leaseId)) {
        candidates.set(identity.leaseId, identity);
        if (candidates.size === MAX_LEASE_BATCH) {
          return [...candidates.values()];
        }
      }
    }
    for (const identity of this.active.values()) {
      if (
        !this.terminalLeaseIds.has(identity.leaseId) &&
        (this.closing || !this.desired.has(identity.path))
      ) {
        candidates.set(identity.leaseId, identity);
        if (candidates.size === MAX_LEASE_BATCH) break;
      }
    }
    if (candidates.size < MAX_LEASE_BATCH) {
      for (const identity of this.pending.values()) {
        if (
          !this.terminalLeaseIds.has(identity.leaseId) &&
          identity.attempted &&
          (this.closing || !this.desired.has(identity.path))
        ) {
          candidates.set(identity.leaseId, identity);
          if (candidates.size === MAX_LEASE_BATCH) break;
        }
      }
    }
    for (const identity of candidates.values()) {
      this.releasing.set(identity.leaseId, identity);
    }
    return [...candidates.values()];
  }

  private forgetReleased(identity: LeaseIdentity<Path>): void {
    this.releasing.delete(identity.leaseId);
    if (this.active.get(identity.path)?.leaseId === identity.leaseId) {
      this.active.delete(identity.path);
    }
    if (this.pending.get(identity.path)?.leaseId === identity.leaseId) {
      this.pending.delete(identity.path);
    }
  }

  private discardUnattemptedCancellations(): void {
    for (const [path, identity] of this.pending) {
      if (!identity.attempted && (this.closing || !this.desired.has(path))) {
        this.pending.delete(path);
      }
    }
  }

  private beginTerminalClose(error: Error): void {
    if (!this.terminalFailure) this.terminalFailure = error;
    this.closing = true;
    this.desired.clear();
    this.inactive.clear();
    this.workVersion += 1;
  }

  private knownLeaseIds(): Set<string> {
    const known = new Set(this.terminalLeaseIds);
    for (const identity of this.active.values()) known.add(identity.leaseId);
    for (const identity of this.pending.values()) known.add(identity.leaseId);
    for (const identity of this.releasing.values()) known.add(identity.leaseId);
    return known;
  }

  private async releaseBatch(batch: LeaseIdentity<Path>[]): Promise<void> {
    let response: WatchLeaseResponse;
    try {
      response = await this.transport.release({
        owner: this.owner,
        leaseReleases: batch.map(({ leaseId }) => ({ leaseId })),
        workspace: cloneWorkspace(this.workspace),
      });
    } catch {
      await this.retry();
      return;
    }
    let outcomes: Map<string, WatchLeaseOutcome>;
    try {
      outcomes = outcomeMap(response, batch, false);
    } catch (error) {
      for (const identity of batch) {
        this.terminalLeaseIds.add(identity.leaseId);
      }
      this.beginTerminalClose(
        error instanceof Error
          ? error
          : new Error("filesystem watch release response was malformed"),
      );
      return;
    }
    const terminalOutcome = batch
      .map((identity) => outcomes.get(identity.leaseId))
      .find(
        (outcome) =>
          outcome?.status === "terminal" ||
          outcome?.status === "policy-ignored",
      );
    if (terminalOutcome) {
      for (const identity of batch) {
        const outcome = outcomes.get(identity.leaseId);
        if (outcome?.status === "accepted") {
          this.forgetReleased(identity);
        } else {
          this.terminalLeaseIds.add(identity.leaseId);
        }
      }
      this.beginTerminalClose(
        new Error(
          terminalOutcome.message ??
            `filesystem watch release failed with ${terminalOutcome.status}`,
        ),
      );
      return;
    }
    let shouldRetry = false;
    for (const identity of batch) {
      const outcome = outcomes.get(identity.leaseId);
      if (outcome?.status === "accepted") {
        this.forgetReleased(identity);
      } else if (outcome?.status === "retryable") {
        shouldRetry = true;
      }
    }
    if (shouldRetry) await this.retry();
  }

  private acquireCandidates(): LeaseIdentity<Path>[] {
    const candidates: LeaseIdentity<Path>[] = [];
    for (const path of this.desired) {
      if (this.active.has(path) || this.inactive.has(path)) continue;
      let identity = this.pending.get(path);
      if (!identity) {
        identity = {
          path,
          requestId: this.randomUUID(),
          leaseId: this.randomUUID(),
          attempted: false,
        };
        this.pending.set(path, identity);
      }
      candidates.push(identity);
      if (candidates.length === MAX_LEASE_BATCH) break;
    }
    return candidates;
  }

  private async acquireBatch(batch: LeaseIdentity<Path>[]): Promise<void> {
    for (const identity of batch) identity.attempted = true;
    let response: WatchLeaseResponse;
    try {
      response = await this.transport.acquire({
        owner: this.owner,
        leaseRequests: batch.map(({ requestId, leaseId, path }) => ({
          requestId,
          leaseId,
          path,
        })),
        workspace: cloneWorkspace(this.workspace),
      });
    } catch {
      if (batch.some((identity) => this.desired.has(identity.path))) {
        await this.retry();
      }
      return;
    }
    let outcomes: Map<string, WatchLeaseOutcome>;
    try {
      outcomes = outcomeMap(response, batch, true);
    } catch (error) {
      for (const identity of batch) {
        this.terminalLeaseIds.add(identity.leaseId);
      }
      this.beginTerminalClose(
        error instanceof Error
          ? error
          : new Error("filesystem watch acquire response was malformed"),
      );
      return;
    }
    let shouldRetry = false;
    let terminalOutcome: WatchLeaseOutcome | undefined;
    for (const identity of batch) {
      const outcome = outcomes.get(identity.leaseId);
      switch (outcome?.status) {
        case "accepted":
          this.pending.delete(identity.path);
          this.active.set(identity.path, identity);
          break;
        case "retryable":
          if (this.desired.has(identity.path)) shouldRetry = true;
          break;
        case "policy-ignored":
          this.pending.delete(identity.path);
          if (this.desired.has(identity.path)) this.inactive.add(identity.path);
          break;
        case "terminal":
          this.terminalLeaseIds.add(identity.leaseId);
          terminalOutcome ??= outcome;
          break;
        default:
          if (this.desired.has(identity.path)) shouldRetry = true;
      }
    }
    if (terminalOutcome) {
      this.beginTerminalClose(
        new Error(
          terminalOutcome.message ??
            "filesystem watch acquire failed with terminal",
        ),
      );
      return;
    }
    if (shouldRetry) await this.retry();
  }

  private async closeOwner(): Promise<void> {
    const expectedLeaseIds = this.knownLeaseIds();
    for (;;) {
      let response: WatchLeaseResponse;
      try {
        response = await this.transport.release({
          owner: this.owner,
          closeOwner: true,
          workspace: cloneWorkspace(this.workspace),
        });
      } catch {
        await this.retry();
        continue;
      }
      if (!Array.isArray(response?.outcomes)) {
        throw new Error("filesystem watch close response was malformed");
      }
      const leaseIds = new Set<string>();
      const acceptedLeaseIds: string[] = [];
      let retryable = false;
      for (const outcome of response.outcomes) {
        if (
          !isWatchLeaseOutcome(outcome) ||
          outcome.requestId !== null ||
          typeof outcome.leaseId !== "string" ||
          !expectedLeaseIds.has(outcome.leaseId) ||
          leaseIds.has(outcome.leaseId) ||
          outcome.leaseId.length === 0
        ) {
          throw new Error("filesystem watch close response was malformed");
        }
        leaseIds.add(outcome.leaseId);
        if (
          outcome.status === "terminal" ||
          outcome.status === "policy-ignored"
        ) {
          throw new Error(
            outcome.message ??
              `filesystem watch close failed with ${outcome.status}`,
          );
        }
        if (outcome.status === "retryable") retryable = true;
        if (outcome.status === "accepted") {
          acceptedLeaseIds.push(outcome.leaseId);
        }
      }
      for (const leaseId of acceptedLeaseIds) {
        expectedLeaseIds.delete(leaseId);
      }
      if (retryable) {
        await this.retry();
        continue;
      }
      return;
    }
  }

  private async drain(): Promise<void> {
    for (;;) {
      this.discardUnattemptedCancellations();
      const releases = this.releaseCandidates();
      if (releases.length > 0) {
        await this.releaseBatch(releases);
        continue;
      }
      if (this.closing) {
        try {
          await this.closeOwner();
        } catch (error) {
          if (!this.terminalFailure) {
            this.terminalFailure =
              error instanceof Error
                ? error
                : new Error("filesystem watch close failed");
          }
          this.terminal = true;
          throw this.terminalFailure;
        }
        this.active.clear();
        this.pending.clear();
        this.releasing.clear();
        this.terminalLeaseIds.clear();
        this.closed = true;
        if (this.terminalFailure) {
          this.terminal = true;
          throw this.terminalFailure;
        }
        return;
      }
      const acquisitions = this.acquireCandidates();
      if (acquisitions.length > 0) {
        await this.acquireBatch(acquisitions);
        continue;
      }
      return;
    }
  }
}

export function watchAdd(paths: string[], owner?: string): Promise<void> {
  if (paths.length === 0) return Promise.resolve();
  const request = invoke<void>("fs_watch_add", {
    paths,
    owner,
    workspace: currentWorkspaceEnv(),
  });
  return owner ? request : request.catch(() => undefined);
}

export function watchRemove(paths: string[], owner?: string): Promise<void> {
  if (paths.length === 0) return Promise.resolve();
  const request = invoke<void>("fs_watch_remove", {
    paths,
    owner,
    workspace: currentWorkspaceEnv(),
  });
  return owner ? request : request.catch(() => undefined);
}

export type WatchOperations = {
  add: (paths: string[], owner: string) => Promise<void>;
  remove: (paths: string[], owner: string) => Promise<void>;
};

const retryWatchOperation = () =>
  new Promise<void>((resolve) => setTimeout(resolve, 100));

/** A root that already ends in `/` (the filesystem root) is its own prefix. */
export function isUnderRoot(path: string, root: string): boolean {
  if (path === root) return true;
  return path.startsWith(root.endsWith("/") ? root : `${root}/`);
}

function desiredWatchPaths(
  rootPath: string | null,
  expanded: ReadonlySet<string>,
): Set<string> {
  const desired = new Set<string>();
  if (!rootPath) return desired;
  desired.add(rootPath);
  for (const path of expanded) {
    if (isUnderRoot(path, rootPath)) desired.add(path);
  }
  return desired;
}

/**
 * Reconciles one Explorer instance's acknowledged backend ownership.
 *
 * Only one IPC is active at a time. `possiblyOwned` deliberately includes an
 * add before its acknowledgement: if the response is lost and the desired root
 * changes, an idempotent remove still releases the backend owner. Rejected
 * operations retry until the latest desired set is acknowledged.
 */
export class ExplorerWatchCoordinator {
  private desired = new Set<string>();
  private confirmed = new Set<string>();
  private possiblyOwned = new Set<string>();
  private drainPromise: Promise<void> | null = null;

  constructor(
    private readonly owner: string,
    private readonly operations: WatchOperations = {
      add: watchAdd,
      remove: watchRemove,
    },
    private readonly retry: () => Promise<void> = retryWatchOperation,
  ) {}

  reconcile(
    rootPath: string | null,
    expanded: ReadonlySet<string>,
  ): Promise<void> {
    this.desired = desiredWatchPaths(rootPath, expanded);
    return this.ensureDrain();
  }

  confirmedPaths(): ReadonlySet<string> {
    return this.confirmed;
  }

  private ensureDrain(): Promise<void> {
    if (!this.drainPromise) {
      this.drainPromise = this.drain().finally(() => {
        this.drainPromise = null;
        if (!this.isConverged()) void this.ensureDrain();
      });
    }
    return this.drainPromise;
  }

  private isConverged(): boolean {
    if (this.confirmed.size !== this.desired.size) return false;
    for (const path of this.desired) {
      if (!this.confirmed.has(path)) return false;
    }
    for (const path of this.possiblyOwned) {
      if (!this.desired.has(path)) return false;
    }
    return true;
  }

  private async drain(): Promise<void> {
    while (!this.isConverged()) {
      const removed = [...this.possiblyOwned].filter(
        (path) => !this.desired.has(path),
      );
      if (removed.length > 0) {
        try {
          await this.operations.remove(removed, this.owner);
          for (const path of removed) {
            this.possiblyOwned.delete(path);
            this.confirmed.delete(path);
          }
        } catch {
          await this.retry();
        }
        continue;
      }

      const added = [...this.desired].filter(
        (path) => !this.confirmed.has(path),
      );
      if (added.length > 0) {
        for (const path of added) this.possiblyOwned.add(path);
        try {
          await this.operations.add(added, this.owner);
          for (const path of added) this.confirmed.add(path);
        } catch {
          await this.retry();
        }
      }
    }
  }
}

export async function listenFsChanged(
  handler: (paths: string[]) => void,
): Promise<() => void> {
  try {
    return await getCurrentWebviewWindow().listen<FsChangedPayload>(
      FS_CHANGED_EVENT,
      (e) => handler(e.payload.paths),
    );
  } catch (cause) {
    throw Object.assign(
      new Error(
        "File changes could not be watched. Try opening the folder again.",
      ),
      { cause },
    );
  }
}

export function parentDir(path: string): string {
  const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  if (i <= 0) return path.slice(0, i + 1) || path;
  return path.slice(0, i);
}
