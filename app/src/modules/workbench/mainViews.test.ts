import { describe, expect, it } from "vitest";
import {
  closeView,
  DEFAULT_MAIN,
  minimizeView,
  moveView,
  openView,
  resolveMain,
  restoreView,
  swapViews,
  TABS_VIEW,
} from "./mainViews";

const known = (id: string) => id === "board" || id === "graph";

describe("resolveMain", () => {
  it("keeps a valid stored order and its folds", () => {
    expect(
      resolveMain(
        { order: ["board", TABS_VIEW, "graph"], minimized: ["graph"] },
        known,
      ),
    ).toEqual({ order: ["board", TABS_VIEW, "graph"], minimized: ["graph"] });
  });

  it("drops unknown and repeated ids, puts the tab stack back, and folds only open views", () => {
    expect(
      resolveMain(
        {
          order: ["gone", "board", "board", 7],
          minimized: [TABS_VIEW, "graph", "board", "board"],
        },
        known,
      ),
    ).toEqual({ order: [TABS_VIEW, "board"], minimized: ["board"] });
  });

  it("reads nothing as the default", () => {
    expect(resolveMain(null, known)).toEqual(DEFAULT_MAIN);
    expect(resolveMain({ order: "x" }, known)).toEqual(DEFAULT_MAIN);
  });
});

describe("main-area operations", () => {
  const three = { order: ["board", TABS_VIEW, "graph"], minimized: [] };

  it("opens to the right once, and unfolds a folded view in place", () => {
    const once = openView(DEFAULT_MAIN, "board");
    expect(once.order).toEqual([TABS_VIEW, "board"]);
    expect(openView(once, "board")).toEqual(once);
    const folded = minimizeView(three, "board");
    expect(openView(folded, "board")).toEqual(three);
  });

  it("closes a view and its fold, never the tab stack", () => {
    const folded = minimizeView(three, "graph");
    expect(closeView(folded, "graph")).toEqual({
      order: ["board", TABS_VIEW],
      minimized: [],
    });
    expect(closeView(three, TABS_VIEW)).toBe(three);
  });

  it("moves one place and stops at the ends", () => {
    expect(moveView(three, "board", 1).order).toEqual([
      TABS_VIEW,
      "board",
      "graph",
    ]);
    expect(moveView(three, "board", -1)).toBe(three);
    expect(moveView(three, "graph", 1)).toBe(three);
    expect(moveView(three, "missing", 1)).toBe(three);
  });

  it("swaps across the tab stack", () => {
    expect(swapViews(three, "board", "graph").order).toEqual([
      "graph",
      TABS_VIEW,
      "board",
    ]);
    expect(swapViews(three, "board", "board")).toBe(three);
  });

  it("never folds the tab stack or a closed view, and restores only a fold", () => {
    expect(minimizeView(three, TABS_VIEW)).toBe(three);
    expect(minimizeView(DEFAULT_MAIN, "board")).toBe(DEFAULT_MAIN);
    const folded = minimizeView(three, "graph");
    expect(folded.minimized).toEqual(["graph"]);
    expect(minimizeView(folded, "graph")).toBe(folded);
    expect(restoreView(folded, "graph")).toEqual(three);
    expect(restoreView(three, "graph")).toBe(three);
  });
});
