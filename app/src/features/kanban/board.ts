/**
 * Pure kanban projections. The board itself is read from the work graph
 * (`KanbanBoard`, DL-336) and its columns are the DECLARATION in declared order
 * (DL-312): this module names no column, so a column a user declares renders
 * with no FE change.
 *
 * Run lifecycle summaries still derive from the durable event log, because the
 * run node in the work graph carries no status.
 */

import {
  type KanbanBoard,
  type KanbanCard,
  SEEDED_WORKFLOW_EVENT_NAMES,
  type WorkflowEvent,
  type WorkflowEventName,
} from "@/lib/hylla/types";

/** One declared column with the selected run's cards in it. */
export interface LaidOutColumn {
  name: string;
  cards: KanbanCard[];
}

/** Cards naming a column the declaration lacks, grouped by that column. */
export interface UndeclaredColumn {
  column: string;
  cards: KanbanCard[];
}

/** {@link layoutBoard}'s result: declared columns in order, plus the refusals. */
export interface BoardLayout {
  columns: LaidOutColumn[];
  undeclared: UndeclaredColumn[];
}

/**
 * Groups ONE run's cards under the declared columns, in declared order. A card
 * whose column is undeclared lands in `undeclared` — never dropped, never given
 * a column of its own — so the viewer can refuse it loudly by name.
 */
export function layoutBoard(board: KanbanBoard, runId: string): BoardLayout {
  const byColumn = new Map<string, KanbanCard[]>();
  for (const col of board.columns) byColumn.set(col.name, []);
  const undeclared = new Map<string, KanbanCard[]>();
  for (const card of board.cards) {
    if (card.run_id !== runId) continue;
    const declared = byColumn.get(card.column);
    if (declared !== undefined) {
      declared.push(card);
    } else {
      const refused = undeclared.get(card.column) ?? [];
      refused.push(card);
      undeclared.set(card.column, refused);
    }
  }
  return {
    columns: board.columns.map((col) => ({
      name: col.name,
      cards: byColumn.get(col.name) ?? [],
    })),
    undeclared: [...undeclared].map(([column, cards]) => ({ column, cards })),
  };
}

/**
 * A run's lifecycle status. `unknown` is the honest answer when the log carries
 * a name this build does not ship: the registry is OPEN (DL-312), so the fold
 * cannot tell whether a user-declared name closed the run, and guessing
 * `running` would show a finished run as in-flight with nothing to see it.
 */
export type RunStatus =
  | "running"
  | "completed"
  | "failed"
  | "cancelled"
  | "unknown";

/** The terminal statuses — the three run-level events the engine closes on. */
type TerminalStatus = Exclude<RunStatus, "running" | "unknown">;

/**
 * A single run's derived lifecycle summary. `status` is running until the run's
 * ONE terminal event arrives, so the derived status is total.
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
 * event is non-terminal / not run-status-bearing.
 */
function terminalStatus(name: WorkflowEventName): TerminalStatus | null {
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

const SEEDED: ReadonlySet<string> = new Set(SEEDED_WORKFLOW_EVENT_NAMES);

/**
 * `true` for a name Hylla did NOT seed — a user's own declaration. Its effect on
 * a run's lifecycle is undeclared to this build, so the fold reports `unknown`
 * rather than inferring one.
 */
function isUnseeded(name: WorkflowEventName): boolean {
  return !SEEDED.has(name);
}

/**
 * Derives one {@link RunSummary} per distinct run from a (possibly interleaved,
 * multi-run) event log. Events with a `null` run_id are ignored (no run to
 * attribute). Output order = first-appearance order of each run_id.
 *
 * A run with no terminal event stays `running`, UNLESS its log carries a name
 * this build does not ship — then `unknown`. A terminal event outranks an
 * unseeded one whatever the order, because the engine emits exactly one.
 */
export function deriveRuns(events: Iterable<WorkflowEvent>): RunSummary[] {
  const byRun = new Map<string, RunSummary>();
  const closed = new Set<string>();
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
        startedTsMs: event.ts_ms,
      };
      byRun.set(event.run_id, summary);
    }
    if (summary.workflow === null && event.workflow !== null) {
      summary.workflow = event.workflow;
    }
    if (event.ts_ms > summary.lastTsMs) {
      summary.lastTsMs = event.ts_ms;
    }
    const terminal = terminalStatus(event.name);
    if (terminal !== null) {
      summary.status = terminal;
      closed.add(event.run_id);
    } else if (!closed.has(event.run_id) && isUnseeded(event.name)) {
      summary.status = "unknown";
    }
  }
  return [...byRun.values()];
}
