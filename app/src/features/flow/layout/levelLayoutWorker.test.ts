import { describe, expect, it } from "vitest";
import { packLevelGraph } from "./levelLayout";
import { answer, resultArrays } from "./levelLayoutWorker";

describe("levelLayoutWorker answer", () => {
  it("lays the request out and lists every result buffer for transfer", () => {
    const { reply, transfer } = answer({
      id: 7,
      graph: packLevelGraph(
        [
          { id: "a", width: 100, height: 40 },
          { id: "b", width: 100, height: 40 },
        ],
        [{ id: "e", upper: "a", lower: "b", kind: "level" }],
      ),
      options: {},
    });
    if (!reply.ok) throw new Error(reply.message);
    expect(reply.id).toBe(7);
    expect([...reply.result.level]).toEqual([0, 1]);
    const r = reply.result;
    expect(transfer).toEqual(resultArrays(r).map((a) => a.buffer));
    expect(new Set(transfer).size).toBe(17);
    // Every typed array of the result is listed, so none is copied.
    const typed = Object.values(r).filter((v) => ArrayBuffer.isView(v));
    expect(typed.every((a) => transfer.includes(a.buffer as ArrayBuffer))).toBe(
      true,
    );
  });

  it("answers an error with its text", () => {
    const { reply, transfer } = answer({
      id: 3,
      graph: packLevelGraph([{ id: "a", width: 1, height: 1 }], []),
      options: { levelGap: -1 },
    });
    expect(reply).toEqual({
      id: 3,
      ok: false,
      message: "The flow layout got levelGap -1; it is a finite number from 0.",
    });
    expect(transfer).toEqual([]);
  });
});
