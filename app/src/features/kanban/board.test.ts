import type { WorkflowEvent, WorkflowEventName } from "@/lib/hylla/types";
import { describe, expect, it } from "vitest";
import { deriveRuns } from "./board";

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
