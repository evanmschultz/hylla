/**
 * Cursor-polling driver for the durable workflow-event log — the live feed the
 * kanban board (K8) rests on. WHY a framework-free {@link WorkflowEventPoller}
 * core wrapped by the {@link useWorkflowEvents} hook (mirrors `useSearch`'s
 * extracted `SearchRunner`): the poll loop + cursor advance + single-in-flight
 * guard is the load-bearing part and must be unit-testable in vitest's node env
 * (fake timers, no DOM), so it lives in a plain class the hook merely bridges to
 * React state.
 *
 * NO SILENT CAPS (SPEC §1.1.22): the poller passes NO `limit`, so the backend
 * fully drains `events_after` — it never truncates. The `truncated` flag is
 * still honoured defensively (re-drain within the same tick) so a future
 * server-side cap could never strand the tail behind the 1000ms interval.
 *
 * The cursor only ever advances to the last SEEN `id` and every fetch is
 * `after: cursor` (strictly-greater on the wire), so a step is never double-
 * counted and a rejected poll never resets the cursor (accumulated events + the
 * position survive a transient failure).
 */

import type { WorkflowEvent } from "@/lib/hylla";
import { createHyllaClient, type HyllaClient } from "@/lib/hylla";
import { useCallback, useEffect, useRef, useState } from "react";
import { type Board, deriveRuns, foldBoard, type RunSummary } from "./board";

/** Poll cadence (ms). One place to tune + inject in tests. ~1s = live enough for
 * a kanban board, cheap enough against a durable append-only log. */
export const POLL_INTERVAL_MS = 1000;

/** Replay cursor for the first poll — `"0"` = full replay from log start (the
 * `events_after` "from the beginning" sentinel, client.ts:208). */
export const INITIAL_CURSOR = "0";

/**
 * Observable feed state the {@link useWorkflowEvents} hook mirrors into React.
 * `events` accumulates the full drained log (id-ordered == emission order);
 * `runs` is its per-run {@link deriveRuns} projection (spans runs, newest wins
 * status). `loading` is true ONLY until the first poll settles (subsequent
 * background polls never flip it); `error` is fail-loud + RETAINED until the
 * next successful poll (never thrown to console).
 */
export interface WorkflowEventsState {
  events: WorkflowEvent[];
  runs: RunSummary[];
  error: string | null;
  loading: boolean;
}

/** Resting state before the first poll settles: empty feed, loading, no error. */
export const INITIAL_WORKFLOW_EVENTS_STATE: WorkflowEventsState = {
  events: [],
  runs: [],
  error: null,
  loading: true,
};

/** Best-effort human message from an unknown throw (surfaced, never console-only). */
function describeError(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/**
 * Framework-free poll driver: on {@link start} it fetches `events_after(cursor)`
 * immediately then every {@link POLL_INTERVAL_MS}, appending new rows and
 * advancing the cursor to the last seen `id`. Emits every state transition
 * through the `onState` sink the hook wires to `setState`.
 *
 * SINGLE IN-FLIGHT (React 19 StrictMode double-mount safe): `inFlight` gates
 * overlapping fetches and {@link start} is idempotent (a live timer short-
 * circuits it), so the mount→cleanup→mount double-invoke yields EXACTLY ONE
 * concurrent poll loop. `running` gates the result-write: a fetch that resolves
 * after {@link stop} (the client takes no abort signal) is dropped, so a real
 * unmount never triggers a post-unmount setState — while the StrictMode restart
 * (which flips `running` back true before the fetch resolves) still commits.
 */
export class WorkflowEventPoller {
  private readonly client: HyllaClient;
  private readonly onState: (next: WorkflowEventsState) => void;
  private readonly intervalMs: number;

  private state: WorkflowEventsState = INITIAL_WORKFLOW_EVENTS_STATE;
  private events: WorkflowEvent[] = [];
  private cursor: string = INITIAL_CURSOR;
  private timer: ReturnType<typeof setInterval> | null = null;
  private inFlight = false;
  private running = false;

  /**
   * @param client the FE seam to poll (a test injects a stub — the swappable FE
   *   API seam, per FE mock policy).
   * @param onState sink invoked with the full next state on every transition.
   * @param intervalMs poll cadence; defaults to {@link POLL_INTERVAL_MS}.
   */
  constructor(
    client: HyllaClient,
    onState: (next: WorkflowEventsState) => void,
    intervalMs: number = POLL_INTERVAL_MS,
  ) {
    this.client = client;
    this.onState = onState;
    this.intervalMs = intervalMs;
  }

  /** Merge a partial into the current state + emit; sole publish point. */
  private setState(patch: Partial<WorkflowEventsState>): void {
    this.state = { ...this.state, ...patch };
    this.onState(this.state);
  }

  /** The kanban {@link Board} for ONE run — {@link foldBoard} over the run-scoped
   * slice of the accumulated log. Pre-scoped by construction (board.rs:114-117):
   * `step_key` only collides across runs, so filtering by `run_id` first keeps
   * the fold single-run (never cross-run corruption). */
  boardFor(runId: string): Board {
    return foldBoard(this.events.filter((e) => e.run_id === runId));
  }

  /**
   * Begin polling. Idempotent: a live timer makes a repeat call a no-op, so the
   * StrictMode double-mount cannot spawn a second loop. Fires one poll
   * immediately (no blank 1s), then on the interval.
   */
  start(): void {
    if (this.timer !== null) return;
    this.running = true;
    void this.poll();
    this.timer = setInterval(() => void this.poll(), this.intervalMs);
  }

  /**
   * Stop polling: clear the interval + drop the result-write (`running = false`),
   * so an in-flight fetch's late resolution is discarded. `inFlight` is left as-is
   * so a StrictMode restart's immediate poll still sees the pending fetch and
   * skips it (no concurrent duplicate). Reusable — the surviving StrictMode mount
   * calls {@link start} again on the same instance.
   */
  stop(): void {
    this.running = false;
    if (this.timer !== null) {
      clearInterval(this.timer);
      this.timer = null;
    }
  }

  /**
   * One poll pass: drains `events_after(cursor)` (looping while a defensive
   * `truncated` flag is set — normally never, since no `limit` is passed),
   * appending rows + advancing the cursor. The `inFlight` guard makes an
   * interval tick that fires mid-fetch a no-op (no overlap); `running` re-checks
   * bail out after {@link stop}. A rejection is retained as fail-loud state; the
   * cursor + accumulated events are untouched (transient-failure resilient).
   */
  private async poll(): Promise<void> {
    if (this.inFlight || !this.running) return;
    this.inFlight = true;
    try {
      let more = true;
      while (more && this.running) {
        const page = await this.client.workflowEvents({ after: this.cursor });
        if (!this.running) return;
        this.applySuccess(page.items);
        more = page.truncated;
      }
    } catch (err) {
      if (this.running)
        this.setState({ error: describeError(err), loading: false });
    } finally {
      this.inFlight = false;
    }
  }

  /** Fold a fetched page into state: append new rows, advance the cursor to the
   * last id, recompute {@link deriveRuns}, clear any prior error, drop `loading`.
   * A no-change poll (empty page, already loaded, no error) emits nothing — the
   * idle 1s tick never churns a React re-render. */
  private applySuccess(items: WorkflowEvent[]): void {
    const recovering = this.state.error !== null || this.state.loading;
    if (items.length === 0) {
      if (recovering) this.setState({ error: null, loading: false });
      return;
    }
    this.events = this.events.concat(items);
    this.cursor = items[items.length - 1].id;
    this.setState({
      events: this.events,
      runs: deriveRuns(this.events),
      error: null,
      loading: false,
    });
  }
}

/** What {@link useWorkflowEvents} returns: the live {@link WorkflowEventsState}
 * spread flat plus a board accessor bound to that exact React event snapshot. */
export interface UseWorkflowEvents extends WorkflowEventsState {
  /** The kanban board for one run, folded from the run-scoped event slice. */
  boardFor: (runId: string) => Board;
}

/**
 * React bridge over {@link WorkflowEventPoller}. Owns ONE poller for the
 * component's lifetime (lazy ref init — never re-created on render, so a poll
 * loop is never orphaned), mirrors its emissions into state, and stops polling
 * on unmount. StrictMode's mount→cleanup→mount double-invoke reuses the same
 * poller (idempotent `start`, `stop` non-terminal), so exactly one loop runs.
 *
 * @param client optional injected seam (tests / a shared client); defaults to
 *   the auto-detected transport.
 * @param intervalMs optional poll cadence override (tests use a short window).
 */
export function useWorkflowEvents(
  client?: HyllaClient,
  intervalMs?: number,
): UseWorkflowEvents {
  const [state, setState] = useState<WorkflowEventsState>(
    INITIAL_WORKFLOW_EVENTS_STATE,
  );
  const pollerRef = useRef<WorkflowEventPoller | null>(null);
  if (pollerRef.current === null) {
    pollerRef.current = new WorkflowEventPoller(
      client ?? createHyllaClient(),
      setState,
      intervalMs,
    );
  }
  const poller = pollerRef.current;

  useEffect(() => {
    poller.start();
    return () => poller.stop();
  }, [poller]);

  // Fold the React-owned snapshot, not the poller's mutable private buffer.
  // `state.events` is replaced only when a successful poll appends rows, so the
  // callback identity is the precise invalidation token for downstream board
  // memos while idle/error-only renders retain the same callback.
  const boardFor = useCallback(
    (runId: string) =>
      foldBoard(state.events.filter((event) => event.run_id === runId)),
    [state.events],
  );

  return { ...state, boardFor };
}
