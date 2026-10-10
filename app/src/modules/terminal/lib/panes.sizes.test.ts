import { describe, expect, it } from "vitest";
import { type PaneNode, removeLeaf, setSplitSizes, splitLeaf } from "./panes";

/** A row of two panes the person dragged to 70/30, inside a column. */
function tree(): PaneNode {
  return {
    kind: "split",
    id: 1,
    dir: "col",
    children: [
      {
        kind: "split",
        id: 2,
        dir: "row",
        sizes: [70, 30],
        children: [
          { kind: "leaf", id: 3 },
          { kind: "leaf", id: 4 },
        ],
      },
      { kind: "leaf", id: 5 },
    ],
  };
}

describe("the sizes the person gave a split (DL-606)", () => {
  it("are set on that split alone, by its id", () => {
    const next = setSplitSizes(tree(), 1, [40, 60]);
    expect(next).toMatchObject({
      sizes: [40, 60],
      children: [{ sizes: [70, 30] }, { kind: "leaf" }],
    });
  });

  it("leave the tree as it was when they did not change", () => {
    const t = tree();
    expect(setSplitSizes(t, 2, [70, 30])).toBe(t);
  });

  it("are refused when they do not fit the split's panes", () => {
    const t = tree();
    expect(setSplitSizes(t, 2, [50, 25, 25])).toBe(t);
  });

  it("go when a pane joins or leaves the split, which lays out anew", () => {
    const joined = splitLeaf(tree(), 4, 9, 10, "row");
    const row = joined.kind === "split" ? joined.children[0] : null;
    expect(row?.kind === "split" && row.children.length).toBe(3);
    expect(row).not.toHaveProperty("sizes");
    const left = removeLeaf(tree(), 5);
    // The column collapsed to the row it held, which kept its own sizes.
    expect(left).toMatchObject({ id: 2, sizes: [70, 30] });
    const three = setSplitSizes(joined, 2, [50, 25, 25]);
    const shrunk = removeLeaf(three, 10);
    expect(
      shrunk?.kind === "split" ? shrunk.children[0] : null,
    ).not.toHaveProperty("sizes");
  });
});
