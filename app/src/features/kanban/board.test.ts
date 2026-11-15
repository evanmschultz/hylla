import type {
  KanbanBoard,
  KanbanColumn,
  KanbanFreeCard,
  WorkflowEvent,
  WorkflowEventName,
} from "@/lib/hylla/types";
import { describe, expect, it } from "vitest";
import {
  columnLabel,
  deriveRuns,
  layoutBoard,
  linkTargetName,
  newestRunFirst,
} from "./board";

describe("columnLabel", () => {
  const columns = [
    { name: "waiting_on_human", label: "Waiting on you", position: 0 },
    { name: "in_review", label: null, position: 1 },
    { name: "Needs Evan", position: 2 },
    { name: "blank_label", label: "  ", position: 3 },
  ];

  it("shows the declared label", () => {
    expect(columnLabel(columns, "waiting_on_human")).toBe("Waiting on you");
  });

  it("reads a column declared with no label from its own id", () => {
    expect(columnLabel(columns, "in_review")).toBe("In review");
    expect(columnLabel(columns, "Needs Evan")).toBe("Needs Evan");
    expect(columnLabel(columns, "blank_label")).toBe("Blank label");
  });

  it("reads an undeclared id the same way, and never invents words for one", () => {
    expect(columnLabel(columns, "some-other_place")).toBe("Some other place");
    // The shipped ids get no words here: only the declaration gives them.
    expect(columnLabel([], "waiting_on_human")).toBe("Waiting on human");
    expect(columnLabel([], "___")).toBe("___");
  });
});

describe("layoutBoard", () => {
  const card = (id: string, column: string): KanbanFreeCard => ({
    id,
    title: id,
    column,
    branch: null,
    body: "",
    version: `${id}-v`,
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
  });
  const board = (columns: KanbanColumn[]): KanbanBoard => ({
    columns,
    runs: [],
    cards: [],
    free_cards: [card("x", "later"), card("y", "now")],
  });

  it("shows columns by their declared position, whatever order they came in", () => {
    const laid = layoutBoard(
      board([
        { name: "later", position: 1 },
        { name: "now", position: 0 },
      ]),
      null,
    );
    expect(laid.columns.map((c) => c.name)).toEqual(["now", "later"]);
  });

  it("leaves a hidden column out, and never refuses its cards as undeclared", () => {
    const laid = layoutBoard(
      board([
        { name: "now", position: 0 },
        { name: "later", position: 1, hidden: true },
      ]),
      null,
    );
    expect(laid.columns.map((c) => c.name)).toEqual(["now"]);
    expect(laid.undeclared).toEqual([]);
    expect(laid.hidden).toEqual([{ name: "later", label: "Later", count: 1 }]);
  });
});

/** Builds a step-targeted event (id order == insertion == emission order). */
function stepEvent(
  id: string,
  step: string,
  name: WorkflowEventName,
  ts = 0,
  runId = "r",
): WorkflowEvent {
  return {
    id,
    ts_ms: ts,
    scope: "step",
    run_id: runId,
    workflow: "wf",
    step_key: step,
    name,
    payload: {},
    caused_by: null,
  };
}

/** Builds a run-level event (no step_key). */
function runEvent(
  id: string,
  name: WorkflowEventName,
  ts = 0,
  runId = "r",
): WorkflowEvent {
  return {
    id,
    ts_ms: ts,
    scope: "run",
    run_id: runId,
    workflow: "wf",
    step_key: null,
    name,
    payload: {},
    caused_by: null,
  };
}

/**
 * Acceptance: deriveRuns over a 2-run interleaved log yields 2 summaries with
 * correct terminal statuses; an in-flight run (no terminal) stays running.
 */
describe("deriveRuns", () => {
  it("derives correct terminal + in-flight statuses from an interleaved log", () => {
    const evs: WorkflowEvent[] = [
      runEvent("01", "run_started", 100, "r1"),
      runEvent("02", "run_started", 110, "r2"),
      stepEvent("03", "a", "step_started", 120, "r1"),
      stepEvent("04", "x", "step_started", 130, "r2"),
      stepEvent("05", "a", "step_failed", 140, "r1"),
      runEvent("06", "run_failed", 150, "r1"), // r1 terminal = failed
      // r2 has no terminal → stays running
    ];
    const runs = deriveRuns(evs);
    expect(runs).toHaveLength(2);
    // First-appearance order preserved.
    expect(runs.map((r) => r.runId)).toEqual(["r1", "r2"]);
    const r1 = runs[0];
    const r2 = runs[1];
    expect(r1.status).toBe("failed");
    expect(r1.lastTsMs).toBe(150);
    expect(r1.startedTsMs).toBe(100); // first-appearance ts = run start
    expect(r1.workflow).toBe("wf");
    expect(r2.status).toBe("running"); // in-flight
    expect(r2.lastTsMs).toBe(130);
    expect(r2.startedTsMs).toBe(110); // start pinned to first event, not latest
  });

  it("maps each terminal event kind to its status; ignores null run_id", () => {
    const evs: WorkflowEvent[] = [
      runEvent("01", "run_started", 1, "done_run"),
      runEvent("02", "workflow_completed", 2, "done_run"),
      runEvent("03", "run_started", 3, "cx_run"),
      runEvent("04", "run_cancelled", 4, "cx_run"),
      // null run_id row is attributed to no run.
      { ...runEvent("05", "audit_discrepancy", 5, "ignored"), run_id: null },
    ];
    const runs = deriveRuns(evs);
    expect(runs).toHaveLength(2);
    expect(runs.find((r) => r.runId === "done_run")?.status).toBe("completed");
    expect(runs.find((r) => r.runId === "cx_run")?.status).toBe("cancelled");
  });

  it("an expired human gate leaves the run open, not silently completed", () => {
    // The gate event is seeded and gate-scoped: the engine takes the DECLARED
    // expiry action, so this event alone closes nothing.
    const runs = deriveRuns([
      runEvent("01", "run_started", 1),
      runEvent("02", "human_gate_expired", 2),
    ]);
    expect(runs[0].status).toBe("running");
  });

  it("an unseeded name reads unknown, never in-flight", () => {
    const runs = deriveRuns([
      runEvent("01", "run_started", 1),
      runEvent("02", "user_declared_thing", 2),
    ]);
    expect(runs[0].status).toBe("unknown");
  });

  it("a terminal event outranks an unseeded one in either order", () => {
    const after = deriveRuns([
      runEvent("01", "user_declared_thing", 1),
      runEvent("02", "run_failed", 2),
    ]);
    expect(after[0].status).toBe("failed");
    const before = deriveRuns([
      runEvent("01", "run_failed", 1),
      runEvent("02", "user_declared_thing", 2),
    ]);
    expect(before[0].status).toBe("failed");
  });
});

/**
 * Two runs can end in the same millisecond. The event log is id-ordered, so the
 * run whose last event comes later in the log is the newer one.
 */
describe("newestRunFirst", () => {
  it("ranks a same-millisecond tie by the later last event in the log", () => {
    const runs = deriveRuns([
      runEvent("01", "run_started", 100, "failed_run"),
      runEvent("02", "run_started", 100, "inflight_run"),
      runEvent("03", "run_failed", 200, "failed_run"),
      stepEvent("04", "a", "step_started", 200, "inflight_run"),
    ]);
    const order = [...runs].sort(newestRunFirst).map((r) => r.runId);
    expect(order).toEqual(["inflight_run", "failed_run"]);
  });

  it("ranks by last time first, whatever the log position", () => {
    const runs = deriveRuns([
      runEvent("01", "run_started", 300, "late_clock"),
      runEvent("02", "run_started", 100, "early_clock"),
    ]);
    const order = [...runs].sort(newestRunFirst).map((r) => r.runId);
    expect(order).toEqual(["late_clock", "early_clock"]);
  });
});

describe("linkTargetName", () => {
  const card = (id: string, title: string): KanbanFreeCard => ({
    id,
    title,
    column: "backlog",
    branch: null,
    body: "",
    version: "v1",
    author: "lead",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
  });
  const here = card("hylla.work@main/card/here", "Here");
  const there = card("hylla.work@main/card/there", "There");
  const archived = "hylla.work@main/card/archived";

  it("names a card off the board by the title its link carries", () => {
    expect(
      linkTargetName({ kind: "card", id: archived, title: "Alpha" }, here, [
        here,
        there,
      ]),
    ).toBe("Alpha");
  });

  it("names a card on the board by the board's title, never the link's", () => {
    expect(
      linkTargetName({ kind: "card", id: there.id, title: "Old" }, here, [
        here,
        there,
      ]),
    ).toBe("There");
  });

  it("names nothing for a card off the board whose link carries no title", () => {
    expect(
      linkTargetName({ kind: "card", id: archived }, here, [here, there]),
    ).toBeNull();
  });
});
