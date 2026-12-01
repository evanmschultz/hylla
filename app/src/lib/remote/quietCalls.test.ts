import { describe, expect, it } from "vitest";
import { paceOf, QUIET_CALLS } from "./quietCalls";

describe("quiet calls", () => {
  // A call put on this list no longer starts or extends the cover beat that
  // hides typing, so each one added is a change a reviewer must see here. The
  // pin holds the list still; it does not show what causes each call.
  it("names exactly the calls sent marked quiet, each with its reason", () => {
    expect([...QUIET_CALLS.keys()]).toEqual([
      "hylla_kanban_board_mark",
      "hylla_kanban_board_since",
      "hylla_kanban_board_graph",
      "hylla_workflow_events",
      "pty_pause",
      "pty_resume",
      "remote_sessions",
      "hylla_graph_head",
    ]);
    for (const [cmd, why] of QUIET_CALLS)
      expect(why.trim(), `${cmd} needs its reason`).not.toBe("");
  });

  it("calls a listed command quiet and leaves every other unmarked", () => {
    expect(paceOf("hylla_kanban_board_mark")).toBe("quiet");
    expect(paceOf("hylla_kanban_board_graph")).toBe("quiet");
    expect(paceOf("pty_write")).toBeUndefined();
    expect(paceOf("hylla_draft_save")).toBeUndefined();
  });
});
