import { describe, expect, it } from "vitest";
import { benchGraph } from "../benchGraph";
import {
  buildFlowIndex,
  flowIndexBuffers,
  joinFlowIndex,
  queryVisible,
} from "../flowIndex";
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

  it("builds the surface's index when asked, the same as the page would, and transfers it", () => {
    const bench = benchGraph(300, 6, { blocks: 2 });
    const { reply, transfer } = answer({
      id: 1,
      graph: bench.graph,
      options: { blockHeader: 24 },
      index: true,
    });
    if (!reply.ok || reply.index === undefined)
      throw new Error("no index in the reply");
    expect(reply.indexMs).toBeGreaterThanOrEqual(0);
    for (const buffer of flowIndexBuffers(reply.index))
      expect(transfer).toContain(buffer);
    expect(new Set(transfer).size).toBe(transfer.length);
    const sent = joinFlowIndex(
      reply.index,
      reply.result,
      bench.width,
      bench.height,
    );
    const page = buildFlowIndex(reply.result, bench.width, bench.height);
    for (const view of [
      { x0: 0, y0: 0, x1: 600, y1: 400 },
      { x0: 300, y0: 900, x1: 1500, y1: 2000 },
    ]) {
      expect(queryVisible(sent, view)).toEqual(queryVisible(page, view));
    }
  });

  it("sends no index unless asked", () => {
    const { reply } = answer({
      id: 2,
      graph: packLevelGraph([{ id: "a", width: 1, height: 1 }], []),
      options: {},
    });
    expect(reply.ok && reply.index).toBe(undefined);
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
