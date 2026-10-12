import { describe, expect, it } from "vitest";
import { layoutFlow } from "./flowLayout";

const box = (id: string) => ({ id, width: 100, height: 40 });

describe("layoutFlow", () => {
  it("puts foundations left of what relies on them, and nothing on top of anything", () => {
    const r = layoutFlow({
      nodes: ["a", "b", "c", "d", "lone"].map(box),
      edges: [
        { from: "a", to: "b" },
        { from: "b", to: "c" },
        { from: "d", to: "c" },
      ],
    });
    const x = (id: string) => r.positions.get(id)?.x ?? Number.NaN;
    expect(x("c")).toBeLessThan(x("b"));
    expect(x("b")).toBeLessThan(x("a"));
    expect(r.column.get("c")).toBe(0);
    expect(r.column.get("a")).toBe(2);
    const all = [...r.positions.values()];
    for (let i = 0; i < all.length; i += 1)
      for (let j = i + 1; j < all.length; j += 1) {
        const overlap =
          Math.abs(all[i].x - all[j].x) < 100 &&
          Math.abs(all[i].y - all[j].y) < 40;
        expect(overlap).toBe(false);
      }
  });

  it("names the block of nodes no edge reaches, below the flow", () => {
    const r = layoutFlow({
      nodes: ["a", "b", "lone"].map(box),
      edges: [{ from: "a", to: "b" }],
    });
    expect(r.column.get("lone")).toBe(-1);
    expect(r.blocks).toHaveLength(1);
    expect(r.blocks[0].label).toContain("(1)");
    expect(r.positions.get("lone")?.y).toBeGreaterThan(
      r.positions.get("a")?.y ?? 0,
    );
  });

  it("ends on a cycle", () => {
    const r = layoutFlow({
      nodes: ["x", "y"].map(box),
      edges: [
        { from: "x", to: "y" },
        { from: "y", to: "x" },
      ],
    });
    expect(r.positions.size).toBe(2);
  });
});
