/**
 * Pure TS kanban fold — the FE mirror of `crates/hylla-workflow/src/board.rs`.
 *
 * The board is a deterministic projection: {@link foldBoard} over an ordered
 * event slice yields the same result as replaying the durable log, so the FE
 * rebuilds it from `workflowEvents({ after: "0" })` (K3 seam) with ZERO backend
 * fold logic — exactly the `board.rs:4-6` designed structure ("FE can rebuild it
 * from events_after"). Every step instance sits in EXACTLY one column (a `Map`
 * keyed by step_key = single-column by construction, mirroring the Rust
 * `BTreeMap<step_key, Column>`).
 *
 * WHY a hand-mirror rather than a shared wire type: the name→column mapping is
 * behaviour, not data, and lives in `EventName::board_column` (board.rs:53-78).
 * This module reproduces that total mapping byte-for-byte; the taxonomy-drift
 * test iterates {@link WORKFLOW_EVENT_NAMES} so any backend add/rename/drop
 * surfaces as one failing FE test, never a silent unhandled event.
 */

import { WORKFLOW_EVENT_NAMES } from "@/lib/hylla/types";
import type { WorkflowEvent, WorkflowEventName } from "@/lib/hylla/types";

/**
 * The eight kanban columns (DL-10 OQ6) — byte-exact snake_case wire tokens in
 * `board.rs:22-45` declaration order. `backlog` is ENGINE-SEEDED ONLY: no event
 * maps to it ({@link boardColumn} never returns it), so the pure event fold
 * structurally cannot place a step there — the engine seeds it from the def
 * before any lifecycle event fires.
 */
export const KANBAN_COLUMNS = [
  "backlog",
  "ready",
  "running",
  "blocked",
  "waiting_on_human",
  "failed",
  "skipped",
  "done",
] as const;

/** One kanban column — the union derived from {@link KANBAN_COLUMNS}. */
export type Column = (typeof KANBAN_COLUMNS)[number];

/**
 * Thrown when {@link boardColumn} receives a name outside the closed 20-member
 * taxonomy ({@link WORKFLOW_EVENT_NAMES}). Fail-loud (HYLLA.md §3): an
 * off-taxonomy row is corpus/version drift, NEVER a silent `null` swallow.
 */
export class KanbanTaxonomyError extends Error {
  constructor(readonly name_: string) {
    super(
      `kanban fold: off-taxonomy event name "${name_}" — no board_column mapping`,
    );
    this.name = "KanbanTaxonomyError";
  }
}

/**
 * The column a step MOVES TO when this event targets it, or `null` for events
 * that do not transition a step (run-level lifecycle, QA/audit + fusion
 * annotations — a step's column is driven by its own `step_*`/`gate_*` events).
 * TOTAL byte-mirror of `EventName::board_column` (board.rs:53-78): keeping it
 * total + explicit makes the fold deterministic and its "invents no state"
 * property auditable. Off-taxonomy input throws {@link KanbanTaxonomyError}
 * (never returns `null` for an unknown name).
 */
export function boardColumn(name: WorkflowEventName): Column | null {
  switch (name) {
    case "step_scheduled":
      return "ready";
    case "step_started":
      return "running";
    case "step_completed":
      return "done";
    case "step_failed":
      return "failed";
    // Retry re-queues the step for another run.
    case "step_retrying":
      return "ready";
    case "step_skipped":
      return "skipped";
    case "gate_blocked":
      return "blocked";
    // A cleared gate returns the step to the ready lane.
    case "gate_passed":
      return "ready";
    case "human_gate_waiting":
      return "waiting_on_human";
    // A resumed human gate puts the step back to running.
    case "human_gate_resumed":
      return "running";
    // Run-level lifecycle + annotation events move no column.
    case "run_started":
    case "run_failed":
    case "run_cancelled":
    case "workflow_completed":
    case "qa_failed_repeated":
    case "audit_discrepancy":
    case "fusion_panel_completed":
    case "fusion_degraded":
    case "agent_spawned":
    case "agent_promoted_to_audit":
      return null;
    default:
      // Unreachable for the compile-time-closed union; guards runtime rows that
      // carry an off-taxonomy name (fail-loud, mirrors the Rust total match).
      throw new KanbanTaxonomyError(name satisfies never);
  }
}

/**
 * A versioned kanban board — the pure fold of ONE run's events. `version` counts
 * folded events (monotonic change marker the FE compares without diffing the
 * whole board); `columns` maps step_key → its single current column.
 */
export interface Board {
  /** Count of events folded (monotonic; mirrors `Board::version` board.rs:87). */
  version: number;
  /** step_key → its single current column (single-column-per-step by `Map` key). */
  columns: Map<string, Column>;
}

/**
 * Pure fold of an ordered event slice into a {@link Board}. Deterministic:
 * folding twice, or applying incrementally one event at a time, yields an equal
 * board, and replaying the durable log reproduces the identical result.
 *
 * **Caller MUST pre-scope `events` to a SINGLE run** (e.g.
 * `workflowEvents({ runId })`). `step_key` is only unique WITHIN a run, so
 * folding multiple runs collides identical keys into one column
 * (last-writer-wins) — cross-run corruption, not a truncation (board.rs:114-117).
 */
export function foldBoard(events: Iterable<WorkflowEvent>): Board {
  const columns = new Map<string, Column>();
  let version = 0;
  for (const event of events) {
    // Always advance version; move a step iff it both targets a step_key AND
    // the event maps to a column. No other state is invented (board.rs:99-108).
    version += 1;
    const col = boardColumn(event.name);
    if (col !== null && event.step_key !== null) {
      columns.set(event.step_key, col);
    }
  }
  return { version, columns };
}

/** A run's lifecycle status — running (in-flight) or one terminal state. */
export type RunStatus = "running" | "completed" | "failed" | "cancelled";

/**
 * A single run's derived lifecycle summary. `status` is running until the run's
 * ONE terminal event arrives (engine emits exactly-one terminal on every exit
 * path — engine.rs:662-668), so the derived status is total.
 */
export interface RunSummary {
  /** The run id (`WorkflowEvent.run_id`). */
  runId: string;
  /** The owning workflow id (first non-null seen for the run), or `null`. */
  workflow: string | null;
  /** Lifecycle status — {@link RunStatus}. */
  status: RunStatus;
  /** Latest `ts_ms` observed across the run's events (recency marker). */
  lastTsMs: number;
  /** `ts_ms` of the run's FIRST event (id-ordered log ⇒ run start). Surfaced in
   * the run selector so duplicate-workflow-named runs are disambiguable by
   * start time for keyboard + screen-reader users (a11y). */
  startedTsMs: number;
}

/**
 * The terminal {@link RunStatus} a run-level event implies, or `null` if the
 * event is non-terminal / not run-status-bearing. Mirrors the run-lifecycle
 * taxonomy (event.rs golden: run_failed / run_cancelled / workflow_completed).
 */
function terminalStatus(
  name: WorkflowEventName,
): Exclude<RunStatus, "running"> | null {
  switch (name) {
    case "workflow_completed":
      return "completed";
    case "run_failed":
      return "failed";
    case "run_cancelled":
      return "cancelled";
    default:
      return null;
  }
}

/**
 * Derives one {@link RunSummary} per distinct run from a (possibly interleaved,
 * multi-run) event log. Unlike {@link foldBoard}, this INTENTIONALLY spans runs:
 * it groups by `run_id`, so pass the full `events_after("0")` stream. Events with
 * a `null` run_id are ignored (no run to attribute). Output order = first-appearance
 * order of each run_id (deterministic given input order). A run with no terminal
 * event stays `running` (in-flight).
 */
export function deriveRuns(events: Iterable<WorkflowEvent>): RunSummary[] {
  const byRun = new Map<string, RunSummary>();
  for (const event of events) {
    if (event.run_id === null) {
      continue;
    }
    let summary = byRun.get(event.run_id);
    if (summary === undefined) {
      summary = {
        runId: event.run_id,
        workflow: event.workflow,
        status: "running",
        lastTsMs: event.ts_ms,
        // First-appearance ts = run start (log is id-ordered == emission order).
        startedTsMs: event.ts_ms,
      };
      byRun.set(event.run_id, summary);
    }
    // Backfill workflow id from the first non-null occurrence.
    if (summary.workflow === null && event.workflow !== null) {
      summary.workflow = event.workflow;
    }
    // Latest ts wins (log is id-ordered == emission order, but ts is the recency
    // signal the FE surfaces).
    if (event.ts_ms > summary.lastTsMs) {
      summary.lastTsMs = event.ts_ms;
    }
    // Terminal event pins the final status (engine emits exactly one).
    const terminal = terminalStatus(event.name);
    if (terminal !== null) {
      summary.status = terminal;
    }
  }
  return [...byRun.values()];
}
