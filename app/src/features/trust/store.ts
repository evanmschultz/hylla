/**
 * The trust prompt's queue: paths a GDD leg refused, waiting on the owner.
 * One dialog at a time — `queue[0]` is the one shown. A pure state container;
 * {@link gate} does the backend calls.
 *
 * STRICT-MODE (React 19 double-mount): {@link TrustState.enqueue} is
 * idempotent by `key`, so a double poll never stacks two dialogs for one path.
 */

import type { TrustKind } from "@/lib/hylla";
import { create } from "zustand";

/** One pending decision. */
export interface TrustPendingAction {
  /** The requested path — dedupes repeated offers of the same request. */
  key: string;
  /** Unique per offer; the authority for resolving the head, never reused. */
  instanceId: string;
  /** The path the owner is asked to trust, shown verbatim. */
  path: string;
  /** `dir` / `repo`, shown as a badge. */
  kind: TrustKind;
}

/** The queue and its mutators. */
export interface TrustState {
  /** FIFO of decisions awaiting the owner; `queue[0]` drives the dialog. */
  queue: TrustPendingAction[];
  /** Appends `action`; a no-op when one with the same `key` is queued. */
  enqueue: (action: TrustPendingAction) => void;
  /** Drops the head IFF it is this offer. Returns whether it was. */
  dequeue: (instanceId: string) => boolean;
  /** Drops every queued offer whose path is no longer pending — decided
   * elsewhere, or cleared — so a stale question never stays on screen. */
  retainPending: (pending: ReadonlySet<string>) => void;
  /** Empties the queue (test isolation). */
  reset: () => void;
}

/** The trust queue. Actions are stable identities (created once). */
export const useTrustStore = create<TrustState>((set) => ({
  queue: [],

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
  retainPending: (pending) =>
    set((s) => {
      const kept = s.queue.filter((a) => pending.has(a.key));
      return kept.length === s.queue.length ? s : { queue: kept };
    }),
  reset: () => set({ queue: [] }),
}));
