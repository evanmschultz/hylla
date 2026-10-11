import { describe, expect, it } from "vitest";
import { type Now, planGiveBack } from "./giveBack";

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
