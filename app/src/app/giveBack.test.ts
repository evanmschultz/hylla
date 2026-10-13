import { describe, expect, it } from "vitest";
import {
  foldLayout,
  type Now,
  planGiveBack,
  planWindowFolds,
} from "./giveBack";

describe("a window too narrow for the sidebars it holds open (DL-615)", () => {
  const side = (collapsed = false, minPx = 220, collapsedPx = 0) => ({
    minPx,
    collapsedPx,
    collapsed,
  });

  it("folds the first open one where both at their least and the rest's share do not fit", () => {
    // 480: 220 + 220 + 30% of 480 = 584.
    expect(planWindowFolds(480, [side(), side(false, 220, 28)], 0.3)).toEqual([
      0,
    ]);
  });

  it("folds nothing where they fit", () => {
    // 800: 220 + 220 + 240 = 680.
    expect(planWindowFolds(800, [side(), side()], 0.3)).toEqual([]);
  });

  it("counts a folded one's edge, and folds the last open one where even it does not fit", () => {
    // 300: 28 + 220 + 90 = 338.
    expect(planWindowFolds(300, [side(true, 220, 28), side()], 0.3)).toEqual([
      1,
    ]);
  });

  it("folds nothing already folded, and asks nothing of a row not laid out", () => {
    expect(planWindowFolds(200, [side(true), side(true)], 0.3)).toEqual([]);
    expect(planWindowFolds(0, [side(), side()], 0.3)).toEqual([]);
  });
});

describe("the row a window fold asks of the layout (DL-615)", () => {
  const target = (
    id: string,
    fold: boolean,
    collapsedPx: number,
    collapsed = false,
  ) => ({ id, minPx: 220, collapsedPx, collapsed, fold });

  it("from a row the window already squeezed: the folded one at its edge, the other at its least, the rest to the workspace, summing to the whole", () => {
    // 620 px, both drawn at 217 (35%), under their least: shares a layout
    // refuses to fold one panel of.
    const next = foldLayout(
      { a: 35, workspace: 30, b: 35 },
      620,
      [target("a", true, 0), target("b", false, 28)],
      "workspace",
    );
    expect(next.a).toBe(0);
    expect(next.b).toBeCloseTo((220 / 620) * 100, 6);
    expect(next.workspace).toBeCloseTo(100 - (220 / 620) * 100, 6);
    expect(next.a + next.workspace + next.b).toBeCloseTo(100, 6);
  });

  it("keeps an open one wider than its least at its own share, and a folded one at its edge", () => {
    const next = foldLayout(
      { a: 0, workspace: 50, b: 50 },
      1000,
      [target("a", false, 0, true), target("b", true, 28)],
      "workspace",
    );
    expect(next.a).toBe(0);
    expect(next.b).toBeCloseTo(2.8, 6);
    expect(next.workspace).toBeCloseTo(97.2, 6);
    const wide = foldLayout(
      { a: 40, workspace: 30, b: 30 },
      1000,
      [target("a", false, 0), target("b", true, 28)],
      "workspace",
    );
    expect(wide.a).toBe(40);
    expect(wide.b).toBeCloseTo(2.8, 6);
    expect(wide.workspace).toBeCloseTo(57.2, 6);
  });
});

const at = (p: Partial<Now>): Now => ({
  wantPx: 260,
  nowPx: 260,
  collapsed: false,
  open: true,
  ...p,
});

describe("giving panels back their widths once a window has room (DL-606)", () => {
  it("resizes a panel the window squeezed", () => {
    expect(planGiveBack(1280, [at({ nowPx: 180 })], 0.3)).toEqual(["resize"]);
  });

  it("opens a panel the window folded, but never one the person folded", () => {
    expect(
      planGiveBack(
        1280,
        [at({ collapsed: true }), at({ collapsed: true, open: false })],
        0.3,
      ),
    ).toEqual(["expand", "none"]);
  });

  it("leaves a row without room as the layout drew it", () => {
    // 260 + 260 wanted, and the rest keeps 30% of 600: 700 > 600.
    expect(
      planGiveBack(600, [at({ collapsed: true }), at({ nowPx: 120 })], 0.3),
    ).toEqual(["none", "none"]);
  });

  it("asks nothing of panels already at their widths, within half a pixel", () => {
    expect(planGiveBack(1280, [at({ nowPx: 260.4 }), at({})], 0.3)).toEqual([
      "none",
      "none",
    ]);
  });

  it("counts no room for a panel the person folded", () => {
    expect(
      planGiveBack(
        700,
        [at({ wantPx: 400, open: false, collapsed: true }), at({ nowPx: 200 })],
        0.3,
      ),
    ).toEqual(["none", "resize"]);
  });

  it("gives back a width a whole pixel off, which a person sees", () => {
    expect(planGiveBack(1280, [at({ nowPx: 259.4 })], 0.3)).toEqual(["resize"]);
  });

  it("counts a panel drawn open, whoever opened it, so giving one back never folds another", () => {
    // 480 wide: one sidebar squeezed to make room for another just opened.
    // Its width back would leave the other no room, so nothing is asked.
    expect(
      planGiveBack(
        480,
        [at({ nowPx: 220 }), at({ nowPx: 220, open: false })],
        0.3,
      ),
    ).toEqual(["none", "none"]);
  });

  it("asks nothing of a row not laid out yet", () => {
    expect(planGiveBack(0, [at({ nowPx: 0 })], 0.3)).toEqual(["none"]);
  });
});
