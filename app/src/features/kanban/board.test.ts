import { describe, expect, it } from "vitest";
import { WORKFLOW_EVENT_NAMES } from "@/lib/hylla/types";
import type { WorkflowEvent, WorkflowEventName } from "@/lib/hylla/types";
import {
  boardColumn,
  deriveRuns,
  foldBoard,
  KANBAN_COLUMNS,
  KanbanTaxonomyError,
  type Column,
} from "./board";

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
  };
}

/**
 * Mirror of `board.rs::lifecycle_transitions`: each step lands in its expected
 * terminal column, version == folded-event count, every step in exactly one
 * column.
 */
describe("foldBoard lifecycle transitions", () => {
  it("places each step in its terminal column (byte-mirror of board.rs)", () => {
    const evs: WorkflowEvent[] = [
      stepEvent("01", "a", "step_scheduled"),
      stepEvent("02", "a", "step_started"),
      stepEvent("03", "a", "step_completed"),
      stepEvent("04", "b", "step_scheduled"),
      stepEvent("05", "b", "gate_blocked"),
      stepEvent("06", "b", "human_gate_waiting"),
      stepEvent("07", "b", "human_gate_resumed"),
      stepEvent("08", "c", "step_started"),
      stepEvent("09", "c", "step_failed"),
      stepEvent("10", "c", "step_retrying"),
      stepEvent("11", "d", "step_skipped"),
    ];
    const board = foldBoard(evs);
    expect(board.columns.get("a")).toBe("done");
    expect(board.columns.get("b")).toBe("running"); // resumed
    expect(board.columns.get("c")).toBe("ready"); // retrying re-queues
    expect(board.columns.get("d")).toBe("skipped");
    expect(board.version).toBe(11);
    expect(board.columns.size).toBe(4); // every step in exactly one column
  });
});

/**
 * Mirror of `board.rs::non_step_events_invent_no_state`: run-level + annotation
 * events advance version but move no column.
 */
describe("foldBoard non-step events", () => {
  it("advances version but invents no column state", () => {
    const evs: WorkflowEvent[] = [
      runEvent("01", "run_started"),
      runEvent("02", "agent_spawned"),
      runEvent("03", "fusion_panel_completed"),
      runEvent("04", "workflow_completed"),
    ];
    const board = foldBoard(evs);
    expect(board.columns.size).toBe(0);
    expect(board.version).toBe(4);
  });

  it("a step_key present but non-placing name moves nothing", () => {
    // agent_spawned maps to null even though this row carries a step_key.
    const board = foldBoard([stepEvent("01", "a", "agent_spawned")]);
    expect(board.columns.size).toBe(0);
    expect(board.version).toBe(1);
  });
});

/**
 * Mirror of `board.rs::kanban_fold_is_deterministic_and_single_column`:
 * fixed-seed pseudo-random sweep — fold is deterministic, version == event
 * count, every mapped column is valid, each step appears exactly once.
 */
describe("foldBoard determinism sweep", () => {
  it("is deterministic + single-column over a fixed-seed event corpus", () => {
    const names: WorkflowEventName[] = [
      "step_scheduled",
      "step_started",
      "step_completed",
      "step_failed",
      "step_retrying",
      "step_skipped",
      "gate_passed",
      "gate_blocked",
      "human_gate_waiting",
      "human_gate_resumed",
      // include some non-placing events to exercise the null arm
      "run_started",
      "fusion_degraded",
    ];
    // SplitMix64-style step over BigInt (deterministic, reproduces byte-for-byte).
    const MASK = (1n << 64n) - 1n;
    let state = 0x9e3779b97f4a7c15n;
    const next = (): bigint => {
      state = (state + 0x9e3779b97f4a7c15n) & MASK;
      let z = state;
      z = ((z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n) & MASK;
      z = ((z ^ (z >> 27n)) * 0x94d049bb133111ebn) & MASK;
      return (z ^ (z >> 31n)) & MASK;
    };
    const valid = new Set<Column>(KANBAN_COLUMNS);

    for (let iter = 0; iter < 200; iter++) {
      const len = Number(next() % 40n);
      const evs: WorkflowEvent[] = [];
      for (let i = 0; i < len; i++) {
        const name = names[Number(next() % BigInt(names.length))];
        const step = `s${next() % 6n}`;
        evs.push(stepEvent(String(i).padStart(4, "0"), step, name));
      }
      const b1 = foldBoard(evs);
      const b2 = foldBoard(evs);
      // Determinism: two folds of the same slice are structurally identical.
      expect(b2.version).toBe(b1.version);
      expect([...b2.columns.entries()].sort()).toEqual(
        [...b1.columns.entries()].sort(),
      );
      // Version == event count.
      expect(b1.version).toBe(len);
      // Every mapped column value is a valid token (single-column = Map keys).
      for (const col of b1.columns.values()) {
        expect(valid.has(col)).toBe(true);
      }
    }
  });
});

/**
 * Acceptance: `boardColumn` is TOTAL over the closed taxonomy — iterate all 20
 * wire names, assert each maps to a Column|null explicitly; an off-taxonomy name
 * throws {@link KanbanTaxonomyError} (never a silent null).
 */
describe("boardColumn totality vs event.rs taxonomy", () => {
  const EXPECTED: Record<WorkflowEventName, Column | null> = {
    run_started: null,
    run_failed: null,
    run_cancelled: null,
    workflow_completed: null,
    step_scheduled: "ready",
    step_started: "running",
    step_completed: "done",
    step_failed: "failed",
    step_retrying: "ready",
    step_skipped: "skipped",
    gate_passed: "ready",
    gate_blocked: "blocked",
    human_gate_waiting: "waiting_on_human",
    human_gate_resumed: "running",
    qa_failed_repeated: null,
    audit_discrepancy: null,
    fusion_panel_completed: null,
    fusion_degraded: null,
    agent_spawned: null,
    agent_promoted_to_audit: null,
  };

  it("maps every one of the 20 taxonomy names explicitly", () => {
    expect(WORKFLOW_EVENT_NAMES).toHaveLength(20);
    for (const name of WORKFLOW_EVENT_NAMES) {
      expect(boardColumn(name)).toBe(EXPECTED[name]);
    }
  });

  it("exactly 10 names place a step, 10 map to null", () => {
    const placed = WORKFLOW_EVENT_NAMES.filter((n) => boardColumn(n) !== null);
    expect(placed).toHaveLength(10);
  });

  it("throws KanbanTaxonomyError on an off-taxonomy name (fail-loud, never null)", () => {
    expect(() => boardColumn("not_a_real_event" as WorkflowEventName)).toThrow(
      KanbanTaxonomyError,
    );
  });
});

/** Acceptance: KANBAN_COLUMNS tokens are byte-equal snake_case in board.rs order. */
describe("KANBAN_COLUMNS wire tokens", () => {
  it("match board.rs:22-45 declaration order byte-for-byte", () => {
    expect([...KANBAN_COLUMNS]).toEqual([
      "backlog",
      "ready",
      "running",
      "blocked",
      "waiting_on_human",
      "failed",
      "skipped",
      "done",
    ]);
  });
});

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
});
