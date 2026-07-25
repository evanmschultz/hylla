/**
 * Zustand store for the FE trust pre-gate (DL-26 R3). Holds the pending-action
 * QUEUE (one dialog at a time, head = the action awaiting a decision) plus the
 * SESSION-ONLY once-grant map. Pure state container — {@link gate} is the sole
 * orchestrator (trustCheck/trustSet + re-dispatch); components read narrow
 * selectors. WHY a queue not a bool: back-to-back gated actions must serialize
 * behind ONE modal without dropping any (each still gets its decision).
 *
 * STRICT-MODE (React 19 double-mount, terax-inherited): {@link enqueue} is
 * IDEMPOTENT by `key` — a re-fired enqueue for an already-queued action is a
 * no-op, so a double-mount / double-dispatch can never stack two dialogs for the
 * same path.
 */

import { create } from "zustand";

import type { TrustKind } from "@/lib/hylla";

/**
 * One trust decision the user must make before its guarded action may run.
 * `run` + `onDeny` are the caller's continuations — re-dispatched verbatim on
 * grant, or invoked on deny so the caller surfaces an abort `[role="alert"]`.
 */
export interface TrustPendingAction {
  /** Exact supplied path key — dedupes identical StrictMode double-enqueues. */
  key: string;
  /** Unique per-action identity — authority for head resolution. Unlike `key`,
   * this is never reused when a path is reset then re-enqueued. */
  instanceId: string;
  /** Supplied path whose trust is decided; rendered VERBATIM in the dialog. */
  path: string;
  /** UX classification badge — `hylla_settings::TrustKind` (`dir`/`repo`). */
  kind: TrustKind;
  /** P1b advisory strings shown in the dialog (live wiring deferred, DL-26 R4). */
  warnings: string[];
  /** The guarded action, re-dispatched on grant (folder OR once). Self-surfaces
   * its own failures — the gate never owns the action's error channel. */
  run: () => void | Promise<void>;
  /** Abort continuation — invoked on deny/dismiss to raise the caller's alert. */
  onDeny: () => void;
}

/** The trust-gate observable state + its mutators. */
export interface TrustState {
  /** FIFO of decisions awaiting the user; `queue[0]` drives the single dialog. */
  queue: TrustPendingAction[];
  /** Session-only "trust once" grants keyed by path — NEVER persisted (reload
   * clears them → the path is asked again, DL-26 acceptance (4)). */
  onceGrants: Record<string, true>;

  /** Append a pending action; no-op if one with the same `key` already queued. */
  enqueue: (action: TrustPendingAction) => void;
  /** CAS-drop the head IFF its unique action instance matches. Returns whether
   * authority was consumed; callers may run continuations only on success. */
  dequeue: (instanceId: string) => boolean;
  /** Record a session-only once-grant for `path`. */
  grantOnce: (path: string) => void;
  /** Drop a session once-grant for `path` — a stored `"denied"` supersedes it
   * (authority: explicit persisted deny wins over a session convenience grant). */
  revokeOnce: (path: string) => void;
  /** True iff `path` holds a live session once-grant (skip re-asking). */
  isGrantedOnce: (path: string) => boolean;
  /** Reset to empty (test isolation). */
  reset: () => void;
}

/** The trust store. Actions are stable identities (created once). */
export const useTrustStore = create<TrustState>((set, get) => ({
  queue: [],
  onceGrants: {},

  enqueue: (action) =>
    set((s) =>
      s.queue.some((a) => a.key === action.key)
        ? s
        : { queue: [...s.queue, action] },
    ),
  dequeue: (instanceId) => {
    let removed = false;
    set((s) => {
      if (s.queue[0]?.instanceId !== instanceId) return s;
      removed = true;
      return { queue: s.queue.slice(1) };
    });
    return removed;
  },
  grantOnce: (path) =>
    set((s) => ({ onceGrants: { ...s.onceGrants, [path]: true } })),
  revokeOnce: (path) =>
    set((s) => {
      if (!s.onceGrants[path]) return s;
      const next = { ...s.onceGrants };
      delete next[path];
      return { onceGrants: next };
    }),
  isGrantedOnce: (path) => Boolean(get().onceGrants[path]),
  reset: () => set({ queue: [], onceGrants: {} }),
}));
