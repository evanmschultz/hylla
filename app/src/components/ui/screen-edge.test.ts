import { describe, expect, it } from "vitest";
import { edgeGap, fittedAlign, SCREEN_EDGE_GAP } from "./screen-edge";

/** An iPhone SE upright, 375 pt across. */
const SE = { left: 0, right: 375 };

describe("which edge of its button a menu opens from", () => {
  it("keeps the edge asked for where the menu fits beside it", () => {
    // A button at the right of a row, as the header's "…" is.
    const button = { left: 300, right: 344 };
    expect(fittedAlign("end", button, 224, SE, SCREEN_EDGE_GAP)).toBe("end");
  });

  it("opens from the button's other edge where the one asked for runs off the screen", () => {
    // Card actions on its own row at a phone's left, 128 wide, its menu 224:
    // lined up with the button's right edge the menu starts 63 pt off screen.
    const button = { left: 33, right: 161 };
    expect(fittedAlign("end", button, 224, SE, SCREEN_EDGE_GAP)).toBe("start");
    const right = { left: 260, right: 360 };
    expect(fittedAlign("start", right, 224, SE, SCREEN_EDGE_GAP)).toBe("end");
  });

  it("counts the margin: a menu that would touch the edge does not fit", () => {
    // Lined up at its right edge the menu would start at 4, inside the margin.
    const button = { left: 100, right: 228 };
    expect(fittedAlign("end", button, 224, SE, SCREEN_EDGE_GAP)).toBe("start");
  });

  it("keeps the edge asked for where no edge fits, for the library to move it inside", () => {
    const button = { left: 150, right: 200 };
    expect(fittedAlign("end", button, 360, SE, SCREEN_EDGE_GAP)).toBe("end");
  });

  it("keeps the whole margin where the screen has room for it", () => {
    expect(edgeGap(224, 375, SCREEN_EDGE_GAP)).toBe(8);
  });

  it("keeps what margin the screen leaves when a menu is nearly as wide", () => {
    // A 208 px menu in a 420 px window at 200%: 210 px across.
    expect(edgeGap(208, 210, SCREEN_EDGE_GAP)).toBe(1);
    expect(edgeGap(240, 210, SCREEN_EDGE_GAP)).toBe(0);
  });

  it("centres where neither edge fits but the middle does", () => {
    const button = { left: 120, right: 250 };
    expect(fittedAlign("start", button, 300, SE, SCREEN_EDGE_GAP)).toBe(
      "center",
    );
  });
});
