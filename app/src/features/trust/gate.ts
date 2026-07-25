/**
 * The FE trust pre-gate (DL-26 R3) — the ONLY orchestrator of {@link useTrustStore}
 * against the backend trust routes (`trustCheck`/`trustSet`, FE0X-fixed). Every
 * trust-boundary action (ingest of a repo/dir) MUST pass through {@link guardTrust}
 * before touching the network: an `"unknown"` path is ASKED (never silently run),
 * matching the ratified trust-popup boundary (HYLLA.md §1 trust boundary).
 *
 * FAIL-CLOSED: a `trustCheck` failure surfaces via `onError` and does NOT run the
 * guarded action (never proceed on an unverifiable path). `"denied"` aborts loud.
 */

import type { HyllaClient, TrustKind } from "@/lib/hylla";

import { type TrustPendingAction, useTrustStore } from "./store";

/** Mint an HMR-resistant identity for one enqueue attempt. */
function mintTrustInstanceId(): string {
  return `trust-${crypto.randomUUID()}`;
}

/** Best-effort human message from an unknown throw (no console-only errors). */
function describe(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/** One guarded action + its trust-boundary metadata + caller continuations. */
export interface GuardRequest {
  /** Live client (Tauri or devserver HTTP) — the trust + action wire. */
  client: HyllaClient;
  /** Path string to trust-check. The backend remains the canonical authority;
   * queue/session dedupe uses exact equality on this supplied value. */
  path: string;
  /** UX classification for the dialog badge. */
  kind: TrustKind;
  /** P1b advisory strings for the dialog (rendered; live wiring deferred). */
  warnings?: string[];
  /** The guarded action — runs iff trusted / granted. CONTRACT: MUST self-surface
   * its own errors and MUST NOT throw/reject to the gate; the grant paths
   * fire-and-forget it, so a rejection would be orphaned (never a persist error). */
  run: () => void | Promise<void>;
  /** Abort surface — invoked on `"denied"` / user-deny (raise `[role="alert"]`). */
  onDeny: () => void;
  /** Surface for a `trustCheck`/`trustSet` transport failure (fail-closed). */
  onError: (message: string) => void;
}

/**
 * Pre-gates `req.run` on `req.path`'s trust. `trustCheck` runs FIRST — a stored
 * decision is authoritative: `"trusted"` → run; `"denied"` → abort loud (and drop
 * any stale session once-grant so it can never resurrect); `"unknown"` → a live
 * session once-grant runs directly, else enqueue the dialog. The enqueue is
 * idempotent, so a StrictMode double-call raises exactly one dialog.
 *
 * WHY check-first (not once-grant-first): a session convenience grant MUST NOT
 * override an explicit persisted `"denied"` set later in the same session — the
 * stored authority wins. Once-grants only short-circuit the genuinely-ambiguous
 * `"unknown"` case, at the cost of one `trustCheck` per already-granted attempt.
 */
export async function guardTrust(req: GuardRequest): Promise<void> {
  const store = useTrustStore.getState();
  let decision: Awaited<ReturnType<HyllaClient["trustCheck"]>>;
  try {
    decision = await req.client.trustCheck(req.path);
  } catch (e) {
    // Fail-closed: an unverifiable path never runs.
    req.onError(describe(e));
    return;
  }
  if (decision === "trusted") {
    await req.run();
    return;
  }
  if (decision === "denied") {
    // Stored deny supersedes a session once-grant — clear it so a later attempt
    // can't reintroduce the bypass, then abort loud.
    store.revokeOnce(req.path);
    req.onDeny();
    return;
  }
  // "unknown": no covering stored decision. A session once-grant covers ONLY
  // this ambiguous case (it never overrode a stored decision above) → run.
  if (store.isGrantedOnce(req.path)) {
    await req.run();
    return;
  }
  // No grant → ask the human (DL-26).
  store.enqueue({
    key: req.path,
    instanceId: mintTrustInstanceId(),
    path: req.path,
    kind: req.kind,
    warnings: req.warnings ?? [],
    run: req.run,
    onDeny: req.onDeny,
  });
}

/**
 * Grant folder-wide trust: PERSIST via `trustSet` (deepest-ancestor covers all
 * descendants → the path is silent on every future attempt), pop the head, then
 * re-dispatch. `trustSet` failure rejects — the caller surfaces it + the head
 * stays queued (retryable), never a silent persist-loss.
 *
 * `action.run` is fired-and-forgotten (NOT awaited) AFTER the persist resolves:
 * only the `trustSet` leg belongs to the returned (persist) promise, so a
 * throwing `run` can never reject `grantFolder` and be misattributed by the
 * caller as a "couldn't save trust" persist failure. `run` self-surfaces its own
 * errors (see {@link GuardRequest.run}) — same fire-and-forget as {@link grantOnce}.
 */
export async function grantFolder(
  client: HyllaClient,
  action: TrustPendingAction,
): Promise<void> {
  await client.trustSet(action.path, action.kind, "trusted");
  if (useTrustStore.getState().dequeue(action.instanceId)) {
    void action.run();
  }
}

/**
 * Grant SESSION-ONLY trust: record in the once-map (NOT persisted — reload
 * re-asks), pop the head, re-dispatch. Never touches `trustSet`.
 */
export function grantOnce(action: TrustPendingAction): void {
  const store = useTrustStore.getState();
  if (!store.dequeue(action.instanceId)) return;
  store.grantOnce(action.path);
  void action.run();
}

/** Deny: pop the head + fire the abort continuation (caller raises the alert). */
export function denyAction(action: TrustPendingAction): void {
  if (useTrustStore.getState().dequeue(action.instanceId)) {
    action.onDeny();
  }
}
