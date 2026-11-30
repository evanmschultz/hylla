import { describe, expect, it } from "vitest";
import {
  clickBackground,
  clickNode,
  EMPTY_STAGE,
  escapeStep,
  fitTarget,
  frameBox,
  outsidePick,
  type Stage,
  type StageNav,
  type StepItem,
  stageKey,
  togglePin,
} from "./stage";
import { MAX_ZOOM } from "./zoomCeiling";

/**
 * A small chain on screen: A uses B, B uses C and D. E stands alone at B's
 * level. Levels: C and D are 0, B and E are 1, A is 2.
 */
const UP: Record<string, string[]> = { B: ["A"], C: ["B"], D: ["B"] };
const DOWN: Record<string, string[]> = { A: ["B"], B: ["C", "D"] };
const LEVEL: Record<string, number> = { A: 2, B: 1, E: 1, C: 0, D: 0 };
const AT: Record<string, { x: number; y: number }> = {
  A: { x: 0, y: 0 },
  B: { x: 10, y: 10 },
  E: { x: 10, y: 40 },
  C: { x: 20, y: 5 },
  D: { x: 20, y: 30 },
};

function item(id: string): StepItem {
  return { id, name: id, kind: "code.function_item", families: ["depends_on"] };
}

const nav: StageNav = {
  step: (id, dir) => ((dir === "up" ? UP : DOWN)[id] ?? []).map(item),
  level: (id) => LEVEL[id],
  atLevel: (level) => Object.keys(LEVEL).filter((id) => LEVEL[id] === level),
  where: (ids) => new Map(ids.map((id) => [id, AT[id]])),
  start: () => "A",
  reach: () => "drawn",
};

const selected = (id: string): Stage => ({
  selection: id,
  pinned: false,
  list: null,
});
const pinned = (id: string): Stage => ({
  selection: id,
  pinned: true,
  list: null,
});
/** While B is pinned, its chain is A, B, C and D. */
const onBChain = (id: string): boolean => ["A", "B", "C", "D"].includes(id);

describe("clicks", () => {
  it("a first click selects and a second click on the same node pins", () => {
    const first = clickNode(EMPTY_STAGE, "B", onBChain);
    expect(first).toEqual(selected("B"));
    expect(clickNode(first, "B", onBChain)).toEqual(pinned("B"));
  });

  it("a click on another node while only selected selects that one", () => {
    expect(clickNode(selected("B"), "E", onBChain)).toEqual(selected("E"));
  });

  it("while pinned, a click on a chain member pins that member", () => {
    expect(clickNode(pinned("B"), "C", onBChain)).toEqual(pinned("C"));
  });

  it("while pinned, a click off the chain changes nothing", () => {
    const s = pinned("B");
    expect(clickNode(s, "E", onBChain)).toBe(s);
  });

  it("a background click does nothing while pinned", () => {
    const s = pinned("B");
    expect(clickBackground(s)).toBe(s);
  });

  it("a background click clears a selection that is not pinned", () => {
    expect(clickBackground(selected("B"))).toEqual(EMPTY_STAGE);
  });

  it("a background click closes an open list but keeps the pin", () => {
    const open = stageKey(pinned("B"), "ArrowRight", nav);
    expect(open?.list).not.toBeNull();
    expect(clickBackground(open as Stage)).toEqual(pinned("B"));
  });
});

describe("Esc steps back once per press", () => {
  it("unpins first, then clears, then is not handled", () => {
    const once = stageKey(pinned("B"), "Escape", nav);
    expect(once).toEqual(selected("B"));
    const twice = stageKey(once as Stage, "Escape", nav);
    expect(twice).toEqual(EMPTY_STAGE);
    expect(stageKey(twice as Stage, "Escape", nav)).toBeNull();
  });

  it("closes an open list before it unpins", () => {
    const open = stageKey(pinned("B"), "ArrowRight", nav) as Stage;
    expect(escapeStep(open)).toEqual(pinned("B"));
  });
});

describe("P and Enter", () => {
  it("P toggles the pin of the selection", () => {
    const on = stageKey(selected("B"), "p", nav);
    expect(on).toEqual(pinned("B"));
    expect(stageKey(on as Stage, "P", nav)).toEqual(selected("B"));
    expect(togglePin(EMPTY_STAGE, "drawn")).toBe(EMPTY_STAGE);
  });

  it("Enter pins the selection, as a second click does", () => {
    expect(stageKey(selected("B"), "Enter", nav)).toEqual(pinned("B"));
  });

  it("Enter on a pinned node changes nothing", () => {
    const s = pinned("B");
    expect(stageKey(s, "Enter", nav)).toBe(s);
  });
});

describe("left is up, right is down", () => {
  it("ArrowLeft moves to the single node one edge up", () => {
    expect(stageKey(selected("B"), "ArrowLeft", nav)).toEqual(selected("A"));
  });

  it("ArrowRight with several nodes one edge down opens a list", () => {
    const s = stageKey(selected("B"), "ArrowRight", nav);
    expect(s?.selection).toBe("B");
    expect(s?.list?.dir).toBe("down");
    expect(s?.list?.items.map((i) => i.id)).toEqual(["C", "D"]);
    expect(s?.list?.active).toBe(0);
  });

  it("ArrowRight with one node one edge down moves to it", () => {
    expect(stageKey(selected("A"), "ArrowRight", nav)).toEqual(selected("B"));
  });

  it("at the end of the chain the state stays the same", () => {
    const top = selected("A");
    expect(stageKey(top, "ArrowLeft", nav)).toBe(top);
    const bottom = selected("C");
    expect(stageKey(bottom, "ArrowRight", nav)).toBe(bottom);
  });

  it("a move while pinned moves the pin", () => {
    expect(stageKey(pinned("B"), "ArrowLeft", nav)).toEqual(pinned("A"));
  });

  it("an arrow with nothing selected starts at the nav's start", () => {
    expect(stageKey(EMPTY_STAGE, "ArrowRight", nav)).toEqual(selected("A"));
  });
});

describe("the list of several", () => {
  const open = (): Stage => stageKey(selected("B"), "ArrowRight", nav) as Stage;

  it("Down and Up move in the list and stop at its ends", () => {
    const down = stageKey(open(), "ArrowDown", nav) as Stage;
    expect(down.list?.active).toBe(1);
    expect(stageKey(down, "ArrowDown", nav)).toBe(down);
    const up = stageKey(down, "ArrowUp", nav) as Stage;
    expect(up.list?.active).toBe(0);
  });

  it("Enter picks the active row and closes the list", () => {
    const down = stageKey(open(), "ArrowDown", nav) as Stage;
    expect(stageKey(down, "Enter", nav)).toEqual(selected("D"));
  });

  it("Esc closes the list and keeps the selection", () => {
    expect(stageKey(open(), "Escape", nav)).toEqual(selected("B"));
  });
});

describe("Up and Down stay on the same level", () => {
  it("move to the next node of the level, top to bottom", () => {
    expect(stageKey(selected("B"), "ArrowDown", nav)).toEqual(selected("E"));
    expect(stageKey(selected("E"), "ArrowUp", nav)).toEqual(selected("B"));
  });

  it("stay put at the level's ends", () => {
    const s = selected("B");
    expect(stageKey(s, "ArrowUp", nav)).toBe(s);
    const alone = selected("A");
    expect(stageKey(alone, "ArrowDown", nav)).toBe(alone);
  });
});

describe("one key event changes the state once", () => {
  it("two Esc presses from a pin step back twice, not three times", () => {
    let s: Stage = pinned("B");
    for (const key of ["Escape", "Escape"]) s = stageKey(s, key, nav) ?? s;
    expect(s).toEqual(EMPTY_STAGE);
  });

  it("a key that is not the graph's is not handled", () => {
    expect(stageKey(selected("B"), "x", nav)).toBeNull();
  });
});

describe("a pick from outside the canvas", () => {
  it("takes the pin when it is on the pinned chain", () => {
    expect(outsidePick(pinned("B"), "C", onBChain)).toEqual(pinned("C"));
  });

  it("drops the pin and selects when it is off the chain", () => {
    expect(outsidePick(pinned("B"), "E", onBChain)).toEqual(selected("E"));
  });

  it("only selects when nothing is pinned", () => {
    expect(outsidePick(selected("B"), "C", onBChain)).toEqual(selected("C"));
  });

  it("a null pick clears everything", () => {
    expect(outsidePick(pinned("B"), null, onBChain)).toEqual(EMPTY_STAGE);
  });
});

describe("the frame of a chain", () => {
  const view = { width: 800, height: 600, pxPerUnitAtZoom1: 1, maxZoom: 40 };

  it("frames a wide chain by its own bounds", () => {
    const box = frameBox([0, 0, 400, 300], view);
    expect(box).toEqual([0, 0, 400, 300]);
  });

  it("widens a chain of one point so the fit stays under the ceiling", () => {
    const [x0, y0, x1, y1] = frameBox([100, 100], view);
    // At the ceiling the view spans 800/40 by 600/40 units.
    expect(x1 - x0).toBeCloseTo(20);
    expect(y1 - y0).toBeCloseTo(15);
    expect((x0 + x1) / 2).toBeCloseTo(100);
    expect((y0 + y1) / 2).toBeCloseTo(100);
  });

  it("reaches as far again below when the lower half is covered", () => {
    expect(frameBox([0, 0, 400, 300], { ...view, reserveBelow: 1 })).toEqual([
      0, 0, 400, 600,
    ]);
    expect(frameBox([0, 0, 400, 300], { ...view, reserveBelow: -1 })).toEqual([
      0, -300, 400, 300,
    ]);
  });

  it("keeps the chain in the free part when the lower 45% is covered", () => {
    const [x0, y0, x1, y1] = frameBox([0, 0, 400, 300], {
      ...view,
      reserveBelow: 1,
      reserveShare: 0.45,
    });
    expect([x0, y0, x1]).toEqual([0, 0, 400]);
    // The chain's 300 units are the upper 55% of the box.
    expect(300 / (y1 - y0)).toBeCloseTo(0.55);
    const flipped = frameBox([0, 0, 400, 300], {
      ...view,
      reserveBelow: -1,
      reserveShare: 0.45,
    });
    expect(flipped[3]).toBe(300);
    expect(300 / (flipped[3] - flipped[1])).toBeCloseTo(0.55);
  });
});

describe("fitTarget", () => {
  const view = {
    width: 800,
    height: 600,
    pxPerUnitAtZoom1: 1,
    maxZoom: MAX_ZOOM,
  };
  const PADDING = 0.12;
  /** The zoom cosmos.gl 3.3.0 takes for a fit to `box` (its zoom getTransform). */
  function fitZoom(box: readonly number[], padding = PADDING): number {
    const [x0, y0, x1, y1] = box;
    return Math.min(
      (view.width * (1 - 2 * padding)) / ((x1 - x0) * view.pxPerUnitAtZoom1),
      (view.height * (1 - 2 * padding)) / ((y1 - y0) * view.pxPerUnitAtZoom1),
    );
  }
  const scene = (positions: number[], sizes?: number[], chain = false) => ({
    positions,
    pointSizes: sizes ?? positions.filter((_, i) => i % 2 === 0).map(() => 5),
    chain,
  });

  it("never fits a one-point graph past the zoom ceiling", () => {
    const box = fitTarget(scene([100, 200]), view);
    expect(box).toHaveLength(4);
    expect(fitZoom(box)).toBeLessThanOrEqual(MAX_ZOOM);
    expect(fitZoom(box, 0)).toBeLessThanOrEqual(MAX_ZOOM);
  });

  it("never fits two points 0.001 apart past the zoom ceiling", () => {
    const box = fitTarget(scene([100, 200, 100.001, 200.001]), view);
    expect(fitZoom(box)).toBeLessThanOrEqual(MAX_ZOOM);
  });

  it("leaves the box of a normal graph as its own bounds", () => {
    expect(fitTarget(scene([0, 0, 1000, 800, 500, 300]), view)).toEqual([
      0, 0, 1000, 800,
    ]);
  });

  it("frames only the drawn points, and nothing when none is drawn", () => {
    expect(
      fitTarget(scene([0, 0, 1000, 800, 5000, 5000], [5, 5, 0]), view),
    ).toEqual([0, 0, 1000, 800]);
    expect(fitTarget(scene([0, 0, Number.NaN, 1, 1000, 800]), view)).toEqual([
      0, 0, 1000, 800,
    ]);
    expect(fitTarget(scene([0, 0], [0]), view)).toEqual([]);
  });

  it("frames a pinned chain into the upper half on a phone, never a whole graph", () => {
    const phone = { ...view, reserveBelow: 1 as const };
    expect(
      fitTarget(scene([0, 0, 1000, 800, 9000, 9000], [5, 5, 0], true), phone),
    ).toEqual([0, 0, 1000, 1600]);
    expect(fitTarget(scene([0, 0, 1000, 800]), phone)).toEqual([
      0, 0, 1000, 800,
    ]);
  });

  it("frames a selection's lit chain above the phone's sheet", () => {
    const sheet = { ...view, reserveBelow: 1 as const, reserveShare: 0.45 };
    // The lit mask stands in for the sizes: only the lit points are framed.
    const [, y0, , y1] = fitTarget(
      scene([0, 0, 1000, 800, 9000, 9000], [1, 1, 0], true),
      sheet,
    );
    expect(y0).toBe(0);
    expect(800 / (y1 - y0)).toBeCloseTo(0.55);
  });
});

describe("a pin holds only a selection whose chain is lit", () => {
  it("P, Enter and the Pin button pin a folded selection; the canvas then unfolds it", () => {
    const folded: StageNav = { ...nav, reach: () => "folded" };
    expect(stageKey(selected("X"), "p", folded)).toEqual(pinned("X"));
    expect(stageKey(selected("X"), "Enter", folded)).toEqual(pinned("X"));
    expect(togglePin(selected("X"), "folded")).toEqual(pinned("X"));
  });

  it("P, Enter and the Pin button refuse a selection a filter hides", () => {
    const filtered: StageNav = { ...nav, reach: () => "filtered" };
    const s = selected("Z");
    expect(stageKey(s, "p", filtered)).toBe(s);
    expect(stageKey(s, "Enter", filtered)).toBe(s);
    expect(togglePin(s, "filtered")).toBe(s);
  });

  it("an unpin is never refused", () => {
    expect(togglePin(pinned("B"), "filtered")).toEqual(selected("B"));
  });
});
