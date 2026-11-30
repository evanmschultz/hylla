import { describe, expect, it } from "vitest";
import { answer } from "./levelLayoutWorker";

describe("levelLayoutWorker answer", () => {
  it("lays the request out and lists every result buffer for transfer", () => {
    const { reply, transfer } = answer({
      id: 7,
      nodes: [
        { id: "a", width: 100, height: 40 },
        { id: "b", width: 100, height: 40 },
      ],
      edges: [{ id: "e", upper: "a", lower: "b", kind: "level" }],
      options: {},
    });
    if (!reply.ok) throw new Error(reply.message);
    expect(reply.id).toBe(7);
    expect([...reply.result.level]).toEqual([0, 1]);
    const r = reply.result;
    expect(transfer).toEqual(
      [r.x, r.y, r.level, r.pointStart, r.points, r.route].map((a) => a.buffer),
    );
    expect(new Set(transfer).size).toBe(6);
  });

  it("answers an error with its text", () => {
    const { reply, transfer } = answer({
      id: 3,
      nodes: [
        { id: "a", width: 1, height: 1 },
        { id: "a", width: 1, height: 1 },
      ],
      edges: [],
      options: {},
    });
    expect(reply).toEqual({
      id: 3,
      ok: false,
      message: "The flow layout got the node id a twice.",
    });
    expect(transfer).toEqual([]);
  });
});
