import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  aimedBox,
  clickBackground,
  clickNode,
  detailPanelShown,
  EMPTY_STAGE,
  edgePoints,
  escapeStep,
  FREE_MARGIN_REM,
  type FrameView,
  fitAllZoom,
  fitFrame,
  fitPadding,
  fitTarget,
  focusTarget,
  frameBox,
  frameKey,
  labelSideMarginPx,
  MAX_LABEL_SIDE_SHARE,
  type NearName,
  outsidePick,
  PHONE_PINNED_SHARE,
  PHONE_SHEET_SHARE,
  PICK_ZOOM,
  PICK_ZOOM_FLOOR_SHARE,
  pickAfterSelect,
  pickShift,
  pickZoom,
  pickZoomFloor,
  pickZoomForNames,
  refitsOnClear,
  reframeFor,
  SHEET_AT_CAP,
  SHEET_MARGIN_PX,
  type SheetView,
  type Sides,
  type Stage,
  type StageNav,
  type StepItem,
  sheetCheck,
  sheetCheckDelay,
  sheetOpen,
  sheetPan,
  sheetUserMoved,
  sheetViewFor,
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

  /**
   * Where a chain lands on screen after cosmos.gl 3.3.0 fits `box` with
   * `padding` (its zoom getTransform: the box centred, scaled to fit inside
   * the padding). Screen y grows down; a reserve of -1 means space y grows up.
   */
  function landed(
    chain: readonly number[],
    box: readonly number[],
    frame: FrameView,
    padding: number,
  ): { top: number; bottom: number } {
    const [x0, y0, x1, y1] = box;
    const k = Math.min(
      (frame.width * (1 - 2 * padding)) / (x1 - x0),
      (frame.height * (1 - 2 * padding)) / (y1 - y0),
    );
    const cy = (y0 + y1) / 2;
    const ys = chain.filter((_, i) => i % 2 === 1);
    const sign = frame.reserveBelow === -1 ? -1 : 1;
    const at = ys.map((y) => frame.height / 2 + sign * k * (y - cy));
    return { top: Math.min(...at), bottom: Math.max(...at) };
  }

  for (const share of [0.45, 0.6, 0.8, 0.9])
    it(`keeps a padded chain above a reserve of ${share}, tall, wide or square`, () => {
      for (const chain of [
        [0, 0, 400, 300],
        [0, 0, 800, 100],
        [0, 0, 100, 600],
      ])
        for (const reserveBelow of [1, -1] as const) {
          const frame: FrameView = {
            ...view,
            reserveBelow,
            reserveShare: share,
            padding: 0.12,
          };
          const padding = fitPadding(0.12, frame);
          const { top, bottom } = landed(
            chain,
            frameBox(chain, frame),
            frame,
            padding,
          );
          expect(top).toBeGreaterThanOrEqual(-1e-6);
          expect(bottom).toBeLessThanOrEqual(view.height * (1 - share) + 1e-6);
        }
    });

  it("keeps the padding it is given while the free part has room for it", () => {
    const frame = { ...view, reserveBelow: 1 as const, reserveShare: 0.6 };
    expect(fitPadding(0.12, frame)).toBe(0.12);
    expect(fitPadding(0.12, { ...frame, reserveBelow: 0 as const })).toBe(0.12);
    expect(fitPadding(0.12, { ...frame, reserveShare: 0.9 })).toBeCloseTo(0.05);
  });
});

/** Shares of a canvas covered from each edge; none unless given. */
function covered(sides: Partial<Sides>): Sides {
  return { top: 0, right: 0, bottom: 0, left: 0, ...sides };
}

/** The sheet bands' layout and the wide band's, with a 320 px info box. */
const SHEET = { sheet: true, sideBoxPx: 320 } as const;
const SIDE = { sheet: false, sideBoxPx: 320 } as const;

describe("the phone's camera on a selection", () => {
  const sheet = { width: 400, height: 600, covered: covered({ bottom: 0.45 }) };
  /** The sheet's top edge: the free part is above it. */
  const top = 600 * 0.55;

  /** A window that does or does not ask for reduced motion. */
  const reduced = (matches: boolean) =>
    vi.stubGlobal("window", { matchMedia: () => ({ matches }) });

  beforeEach(() => {
    reduced(false);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("stays when the node is in view above the sheet", () => {
    expect(sheetPan({ x: 200, y: 100 }, sheet, 500)).toBeNull();
    expect(
      sheetPan({ x: 200, y: top - SHEET_MARGIN_PX }, sheet, 500),
    ).toBeNull();
  });

  it("pans the least distance that lifts a node under the sheet above it", () => {
    const pan = sheetPan({ x: 120, y: 500 }, sheet, 500);
    expect(pan).toEqual({ dx: 0, dy: top - SHEET_MARGIN_PX - 500, ms: 500 });
    // Within the margin of the sheet's top edge counts as under it.
    expect(sheetPan({ x: 120, y: top - 4 }, sheet, 500)?.dy).toBeCloseTo(
      -(SHEET_MARGIN_PX - 4),
    );
  });

  it("brings an off-screen node into the free part", () => {
    expect(sheetPan({ x: -50, y: 100 }, sheet, 500)).toEqual({
      dx: SHEET_MARGIN_PX + 50,
      dy: 0,
      ms: 500,
    });
    expect(sheetPan({ x: 450, y: -30 }, sheet, 500)).toEqual({
      dx: 400 - SHEET_MARGIN_PX - 450,
      dy: SHEET_MARGIN_PX + 30,
      ms: 500,
    });
  });

  it("goes to the same place with no glide under reduced motion", () => {
    const glide = sheetPan({ x: 120, y: 500 }, sheet, 500);
    reduced(true);
    const still = sheetPan({ x: 120, y: 500 }, sheet, 500);
    expect(glide?.ms).toBe(500);
    expect(still).toEqual({ dx: glide?.dx, dy: glide?.dy, ms: 0 });
  });
});

describe("opening the sheet never moves the node just clicked", () => {
  /** A phone held upright, its sheet at the cap. */
  const view = {
    width: 400,
    height: 600,
    covered: covered({ bottom: PHONE_SHEET_SHARE }),
    marginPx: SHEET_MARGIN_PX,
  };
  /** The sheet's top edge. */
  const edge = 600 * (1 - PHONE_SHEET_SHARE);

  beforeEach(() => {
    vi.stubGlobal("window", { matchMedia: () => ({ matches: false }) });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("leaves a node anywhere in the free part where it is", () => {
    for (let x = 0; x <= 400; x += 20)
      for (let y = 0; y <= edge - SHEET_MARGIN_PX; y += 15)
        expect(sheetPan({ x, y }, view, 500), `${x},${y}`).toBeNull();
  });

  it("moves a covered node once, by the least pan, to the nearest free point", () => {
    for (const point of [
      { x: 200, y: 500 },
      { x: 10, y: 590 },
      { x: 395, y: edge },
    ]) {
      const pan = sheetPan(point, view, 500);
      if (pan === null) throw new Error(`no pan for ${JSON.stringify(point)}`);
      // A pan only: the zoom is not part of it.
      expect(Object.keys(pan).sort()).toEqual(["dx", "dy", "ms"]);
      const at = { x: point.x + pan.dx, y: point.y + pan.dy };
      expect(at.y).toBeCloseTo(edge - SHEET_MARGIN_PX);
      expect(at.x).toBe(
        Math.min(Math.max(point.x, SHEET_MARGIN_PX), 400 - SHEET_MARGIN_PX),
      );
      // Where it lands is free, so nothing moves it a second time.
      expect(sheetPan(at, view, 500)).toBeNull();
    }
  });

  it("keeps the margin the view gives, which follows the text size", () => {
    const larger = { ...view, marginPx: 40 };
    expect(sheetPan({ x: 200, y: edge - 30 }, view, 0)).toBeNull();
    expect(sheetPan({ x: 200, y: edge - 30 }, larger, 0)?.dy).toBeCloseTo(-10);
  });
});

describe("a fit keeps 1.5rem from every edge of the part left free", () => {
  const MARGIN = FREE_MARGIN_REM * 16;
  const PADDING = 0.12;
  const base = { pxPerUnitAtZoom1: 1, maxZoom: MAX_ZOOM, padding: PADDING };

  /**
   * Where a chain lands on screen after cosmos.gl 3.3.0 fits `box` with
   * `padding` (its zoom getTransform: the box centred, scaled to fit inside
   * the padding). A reserve of -1 means that space axis runs against the
   * screen's.
   */
  function landedRect(
    chain: readonly number[],
    box: readonly number[],
    frame: FrameView,
    padding: number,
  ): { left: number; right: number; top: number; bottom: number } {
    const [x0, y0, x1, y1] = box;
    const k = Math.min(
      (frame.width * (1 - 2 * padding)) / ((x1 - x0) * frame.pxPerUnitAtZoom1),
      (frame.height * (1 - 2 * padding)) / ((y1 - y0) * frame.pxPerUnitAtZoom1),
    );
    const sx = frame.reserveRight === -1 ? -1 : 1;
    const sy = frame.reserveBelow === -1 ? -1 : 1;
    const xs = chain
      .filter((_, i) => i % 2 === 0)
      .map((x) => frame.width / 2 + sx * k * (x - (x0 + x1) / 2));
    const ys = chain
      .filter((_, i) => i % 2 === 1)
      .map((y) => frame.height / 2 + sy * k * (y - (y0 + y1) / 2));
    return {
      left: Math.min(...xs),
      right: Math.max(...xs),
      top: Math.min(...ys),
      bottom: Math.max(...ys),
    };
  }

  const chains = [
    [0, 0, 400, 300],
    [0, 0, 800, 100],
    [0, 0, 100, 600],
    [50, 50],
    [0, 0, 0.001, 0.001],
  ];

  /** Every frame a band gives: a sheet, pinned or not, either way up; the
   * wide box at the right, either way round; nothing covered. */
  const frames: {
    name: string;
    view: FrameView;
    below: number;
    right: number;
  }[] = [];
  for (const [width, height] of [
    [400, 600],
    [768, 900],
  ])
    for (const share of [PHONE_SHEET_SHARE, PHONE_PINNED_SHARE])
      for (const reserveBelow of [1, -1] as const)
        frames.push({
          name: `sheet ${share} at ${width}x${height}, y ${reserveBelow}`,
          view: { ...base, width, height, reserveBelow, reserveShare: share },
          below: share,
          right: 0,
        });
  for (const reserveRight of [1, -1] as const)
    frames.push({
      name: `box at the right, x ${reserveRight}`,
      view: {
        ...base,
        width: 1100,
        height: 700,
        reserveRight,
        reserveRightShare: 320 / 1100,
      },
      below: 0,
      right: 320 / 1100,
    });
  frames.push({
    name: "nothing covered",
    view: { ...base, width: 800, height: 600 },
    below: 0,
    right: 0,
  });

  for (const { name, view, below, right } of frames)
    it(`frames every chain inside the margin: ${name}`, () => {
      const frame = fitFrame(view, MARGIN);
      const padding = fitPadding(frame.padding ?? 0, frame);
      for (const chain of chains) {
        const at = landedRect(
          chain,
          fitTarget(
            {
              positions: chain,
              pointSizes: chain.filter((_, i) => i % 2 === 0).map(() => 5),
            },
            frame,
          ),
          frame,
          padding,
        );
        const where = `${JSON.stringify(chain)} -> ${JSON.stringify(at)}`;
        expect(at.left, where).toBeGreaterThanOrEqual(MARGIN - 1e-6);
        expect(at.top, where).toBeGreaterThanOrEqual(MARGIN - 1e-6);
        expect(at.right, where).toBeLessThanOrEqual(
          view.width * (1 - right) - MARGIN + 1e-6,
        );
        expect(at.bottom, where).toBeLessThanOrEqual(
          view.height * (1 - below) - MARGIN + 1e-6,
        );
      }
    });

  it("keeps a larger padding it is given", () => {
    const frame = fitFrame({ ...base, width: 800, height: 600 }, MARGIN);
    expect(frame.padding).toBe(PADDING);
    expect(fitFrame({ ...base, width: 100, height: 100 }, MARGIN).padding).toBe(
      MARGIN / 100,
    );
  });

  it("keeps the padding under half a side on a canvas 2rem high", () => {
    const tiny = { ...base, width: 375, height: 32 };
    for (const reserve of [
      {},
      { reserveBelow: 1 as const, reserveShare: 0.5 },
      { reserveRight: 1 as const, reserveRightShare: 0.85 },
    ]) {
      const frame = fitFrame({ ...tiny, ...reserve }, MARGIN);
      const where = JSON.stringify(reserve);
      expect(frame.padding, where).toBeLessThan(0.5);
      expect(fitPadding(frame.padding ?? 0, frame), where).toBeLessThan(0.5);
    }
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
  const scene = (positions: number[], sizes?: number[]) => ({
    positions,
    pointSizes: sizes ?? positions.filter((_, i) => i % 2 === 0).map(() => 5),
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

  it("frames a pinned chain and a whole graph alike into the part a sheet leaves free", () => {
    const phone = { ...view, reserveBelow: 1 as const };
    expect(
      fitTarget(scene([0, 0, 1000, 800, 9000, 9000], [5, 5, 0]), phone),
    ).toEqual([0, 0, 1000, 1600]);
    // The first fit and "Lay out again" under an open sheet: the graph sits
    // above the sheet, not half under it.
    expect(fitTarget(scene([0, 0, 1000, 800]), phone)).toEqual([
      0, 0, 1000, 1600,
    ]);
  });

  it("frames a whole graph into the full canvas when nothing covers it", () => {
    expect(fitTarget(scene([0, 0, 1000, 800]), view)).toEqual([
      0, 0, 1000, 800,
    ]);
  });

  it("keeps a chain's right edge left of the info box beside a wide canvas", () => {
    const side = { ...view, reserveRight: 1 as const, reserveRightShare: 0.25 };
    const box = fitTarget(
      scene([0, 0, 1000, 800, 9000, 9000], [5, 5, 0]),
      side,
    );
    const [x0, , x1] = box;
    // The fit maps the box across the canvas inside its padding: the
    // chain's right edge lands left of the box's left edge.
    const zoom = fitZoom(box);
    const left = (view.width - zoom * (x1 - x0)) / 2;
    expect(left + zoom * (1000 - x0)).toBeLessThanOrEqual(
      view.width * (1 - 0.25),
    );
    // A whole graph keeps clear of the box too.
    expect(fitTarget(scene([0, 0, 1000, 800]), side)).toEqual(box);
  });

  it("keeps a chain's lower edge at the top of the share a box covers", () => {
    const covered = { ...view, reserveBelow: 1 as const, reserveShare: 0.45 };
    const [, y0, , y1] = fitTarget(
      scene([0, 0, 1000, 800, 9000, 9000], [5, 5, 0]),
      covered,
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

describe("frameBox on a canvas with no size", () => {
  it("gives no fit for a canvas 0 wide or 0 high", () => {
    const view = {
      width: 800,
      height: 600,
      pxPerUnitAtZoom1: 1,
      maxZoom: MAX_ZOOM,
    };
    for (const v of [
      { ...view, width: 0 },
      { ...view, height: 0 },
      {
        ...view,
        width: 0,
        height: 0,
        reserveBelow: 1 as const,
        reserveShare: 0.6,
      },
    ]) {
      expect(frameBox([0, 0, 400, 300], v)).toEqual([]);
      expect(fitTarget({ positions: [0, 0], pointSizes: [5] }, v)).toEqual([]);
    }
  });
});

describe("the phone's camera checks a selection against the sheet once it is drawn", () => {
  it("waits while the node is not drawn, then checks once it is", () => {
    const waiting = sheetCheck(null, "X", false, false);
    expect(waiting).toEqual({ checked: null, run: false });
    const drawn = sheetCheck(waiting.checked, "X", false, true);
    expect(drawn).toEqual({ checked: "X", run: true });
    expect(sheetCheck(drawn.checked, "X", false, true)).toEqual({
      checked: "X",
      run: false,
    });
  });

  it("checks again after a pin or a deselect, and never under a pin", () => {
    expect(sheetCheck("X", "X", true, true)).toEqual({
      checked: null,
      run: false,
    });
    expect(sheetCheck("X", null, false, false)).toEqual({
      checked: null,
      run: false,
    });
    expect(sheetCheck(null, "X", false, true)).toEqual({
      checked: "X",
      run: true,
    });
  });

  it("checks A again after a selection a fold hid", () => {
    const a = sheetCheck(null, "A", false, true);
    expect(a).toEqual({ checked: "A", run: true });
    const folded = sheetCheck(a.checked, "B", false, false);
    expect(folded).toEqual({ checked: null, run: false });
    expect(sheetCheck(folded.checked, "A", false, true)).toEqual({
      checked: "A",
      run: true,
    });
  });
});

describe("the share of the canvas the shown info box covers", () => {
  // The info box sits in the graph's own container, which the canvas fills.
  const canvas = { width: 375, height: 600, bottom: 667, right: 375 };
  beforeEach(() => {
    vi.stubGlobal("window", { matchMedia: () => ({ matches: false }) });
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("covers nothing when no box is shown", () => {
    expect(sheetViewFor(canvas, null, SHEET)).toEqual({
      width: 375,
      height: 600,
      covered: covered({}),
    });
    expect(sheetViewFor({ ...canvas, height: 0 }, null, SHEET)).toBeNull();
    expect(sheetViewFor({ ...canvas, width: 0 }, null, SIDE)).toBeNull();
  });

  it("takes the pinned box's share, so a pinned node at the centre is lifted above it", () => {
    const pinned = sheetViewFor(canvas, { pinned: true, top: null }, SHEET);
    expect(pinned?.covered.bottom).toBeCloseTo(PHONE_PINNED_SHARE);
    if (pinned === null) return;
    expect(sheetPan({ x: 187, y: 300 }, pinned, 0)).not.toBeNull();
  });

  it("takes a mounted sheet's own top edge, so it causes no needless pan", () => {
    const short = sheetViewFor(
      canvas,
      { pinned: false, top: canvas.bottom - 120 },
      SHEET,
    );
    expect(short?.covered.bottom).toBeCloseTo(120 / canvas.height);
    if (short === null) return;
    expect(sheetPan({ x: 187, y: 300 }, short, 0)).toBeNull();
  });

  it("aims at the sheet's cap when no sheet is mounted", () => {
    const cap = sheetViewFor(canvas, SHEET_AT_CAP, SHEET);
    expect(cap?.covered.bottom).toBeCloseTo(PHONE_SHEET_SHARE);
  });

  it("measures the sheet against the graph's container, never the window", () => {
    // A 514 px pane, 700 px high, in an 800 px window: the cap is 45% of
    // the pane.
    const pane = { width: 514, height: 700, bottom: 780, right: 1270 };
    const cap = sheetViewFor(pane, SHEET_AT_CAP, SHEET);
    expect(cap?.covered.bottom).toBeCloseTo(PHONE_SHEET_SHARE);
    expect(cap?.covered.right).toBe(0);
  });

  it("covers the right edge with the info box beside a wide canvas", () => {
    const wide = { width: 1280, height: 700, bottom: 760, right: 1280 };
    const cap = sheetViewFor(wide, SHEET_AT_CAP, SIDE);
    expect(cap?.covered.right).toBeCloseTo(320 / 1280);
    expect(cap?.covered.bottom).toBe(0);
    const mounted = sheetViewFor(
      wide,
      { pinned: false, top: 60, left: 1000 },
      SIDE,
    );
    expect(mounted?.covered.right).toBeCloseTo(280 / 1280);
  });
});

describe("a node beside the info box at the right edge", () => {
  // The canvas the report measured: a pane about 600 px wide with the
  // info box over its right 320 px.
  const canvas = { width: 600, height: 700, bottom: 760, right: 1270 };
  const view = sheetViewFor(canvas, SHEET_AT_CAP, SIDE);
  beforeEach(() => {
    vi.stubGlobal("window", { matchMedia: () => ({ matches: false }) });
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("lands a search pick in the middle of the part left free, not under the box", () => {
    const target = focusTarget(canvas, view);
    expect(target.x).toBe((600 - 320) / 2);
    expect(target.y).toBe(350);
    if (view === null) throw new Error("no view");
    expect(sheetPan(target, view, 0)).toBeNull();
  });

  it("pans a node under the box out from under it, and leaves one beside it", () => {
    if (view === null) throw new Error("no view");
    expect(sheetPan({ x: 450, y: 300 }, view, 500)).toEqual({
      dx: 600 - 320 - SHEET_MARGIN_PX - 450,
      dy: 0,
      ms: 500,
    });
    expect(sheetPan({ x: 100, y: 300 }, view, 500)).toBeNull();
    // An uncovered edge keeps no margin: a node near it is in view.
    expect(sheetPan({ x: 4, y: 300 }, view, 500)).toBeNull();
  });
});

describe("one camera move on a phone selection, with no added wait", () => {
  // The canvas fills the graph's container below a 67 px header, on a
  // short phone: the centre lies within the margin of the sheet's cap.
  const canvas = { width: 375, height: 400, bottom: 467, right: 375 };
  /** The highest a node may sit, in canvas pixels, above the sheet at its cap. */
  const capTarget = canvas.height * (1 - PHONE_SHEET_SHARE) - SHEET_MARGIN_PX;
  /** The middle of the part the sheet at its cap leaves free. */
  const freeMiddle = (canvas.height * (1 - PHONE_SHEET_SHARE)) / 2;
  /** The sheet as it first mounts, loading: short. */
  const loading = { pinned: false, top: canvas.bottom - 80 };

  const reduced = (matches: boolean) =>
    vi.stubGlobal("window", { matchMedia: () => ({ matches }) });
  beforeEach(() => {
    reduced(false);
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("aims a first tap above the sheet's cap: one pan, at once", () => {
    const box = aimedBox({
      mounted: loading,
      shown: null,
      target: "X",
      sheetGiven: true,
    });
    expect(box).toEqual(SHEET_AT_CAP);
    const view = sheetViewFor(canvas, box, SHEET);
    expect(view).not.toBeNull();
    if (view === null) return;
    // A node in the lower half.
    const pan = sheetPan({ x: 187, y: 350 }, view, 500);
    expect(pan).toEqual({ dx: 0, dy: capTarget - 350, ms: 500 });
    expect(sheetCheckDelay(1_000, 0)).toBe(0);
  });

  it("aims a new selection above the sheet's cap while the last one's short box shows", () => {
    // The box still shows A's detail; B's may be taller.
    expect(
      aimedBox({ mounted: loading, shown: "A", target: "B", sheetGiven: true }),
    ).toEqual(SHEET_AT_CAP);
  });

  it("aims the same selection, checked again, above the box as it is measured", () => {
    expect(
      aimedBox({ mounted: loading, shown: "X", target: "X", sheetGiven: true }),
    ).toEqual(loading);
    expect(
      aimedBox({ mounted: null, shown: "X", target: "X", sheetGiven: true }),
    ).toEqual(SHEET_AT_CAP);
  });

  it("aims at no box when the canvas has no sheet", () => {
    // The comparison preview mounts the canvas with no info box.
    expect(
      aimedBox({ mounted: null, shown: null, target: "X", sheetGiven: false }),
    ).toBeNull();
    expect(
      aimedBox({ mounted: null, shown: "X", target: "X", sheetGiven: false }),
    ).toBeNull();
  });

  it("aims a first search pick at the middle of the part above the sheet's cap", () => {
    const view = sheetViewFor(
      canvas,
      aimedBox({ mounted: null, shown: null, target: "X", sheetGiven: true }),
      SHEET,
    );
    expect(focusTarget(canvas, view)).toEqual({
      x: canvas.width / 2,
      y: freeMiddle,
    });
    if (view === null) throw new Error("no view");
    expect(sheetPan(focusTarget(canvas, view), view, 0)).toBeNull();
  });

  it("moves nothing on a resize after the first check", () => {
    const first = sheetCheck(null, "X", false, true);
    expect(first.run).toBe(true);
    // A resize, a rotation or an error line re-runs nothing that moves.
    expect(sheetCheck(first.checked, "X", false, true).run).toBe(false);
  });

  it("waits for a zoom glide that runs, then moves once, at its end", () => {
    // The glide ends at 1500; the check comes at 1100.
    expect(sheetCheckDelay(1_100, 1_500)).toBe(400);
    // Once it has ended, nothing is left to wait for.
    expect(sheetCheckDelay(1_600, 1_500)).toBe(0);
  });

  it("moves nothing after the user moved the camera", () => {
    // The user's pan counts as the selection's check.
    const moved = sheetUserMoved("X");
    expect(sheetCheck(moved, "X", false, true).run).toBe(false);
    expect(sheetUserMoved(null)).toBeNull();
  });

  it("aims at the same target with no glide under reduced motion", () => {
    const view = sheetViewFor(canvas, SHEET_AT_CAP, SHEET);
    if (view === null) throw new Error("no view");
    const glide = sheetPan({ x: 187, y: 350 }, view, 500);
    reduced(true);
    expect(sheetPan({ x: 187, y: 350 }, view, 500)).toEqual({
      dx: glide?.dx,
      dy: glide?.dy,
      ms: 0,
    });
    expect(focusTarget(canvas, view)).toEqual({
      x: canvas.width / 2,
      y: freeMiddle,
    });
  });

  it("moves nothing where the centre is free of the box", () => {
    const wide = { width: 1280, height: 700, bottom: 760, right: 1280 };
    expect(focusTarget(wide, null)).toEqual({ x: 640, y: 350 });
    // Beside the box, the middle of what is left.
    const view = sheetViewFor(wide, SHEET_AT_CAP, SIDE);
    expect(focusTarget(wide, view)).toEqual({ x: (1280 - 320) / 2, y: 350 });
  });
});

describe("the node's info box is shown", () => {
  it("for every selection, and never without one", () => {
    expect(detailPanelShown("X")).toBe(true);
    expect(detailPanelShown(null)).toBe(false);
  });

  it("as a sheet over the legend only where the canvas has a sheet", () => {
    expect(sheetOpen(true, "X")).toBe(true);
    expect(sheetOpen(true, null)).toBe(false);
    // The comparison preview has no sheet, so its legend stays.
    expect(sheetOpen(false, "X")).toBe(false);
  });
});

describe("the camera after a resize or a band change", () => {
  const at = {
    settled: true,
    last: "500x400:narrow",
    now: "800x400:wide",
    pickedDrawn: true,
  };

  it("refits once when nothing moved the camera since the last fit", () => {
    expect(reframeFor({ ...at, placed: "fit" })).toBe("fit");
  });

  it("keeps the view once the person, a key move or a pan from under the info box moved the camera, with the selection kept in view", () => {
    expect(reframeFor({ ...at, placed: "moved" })).toBe("keep");
  });

  it("places a picked node again for the new size, never fitting the whole graph", () => {
    expect(reframeFor({ ...at, placed: "pick" })).toBe("pick");
  });

  it("fits the graph when the picked node is no longer drawn, so the pick is left", () => {
    expect(reframeFor({ ...at, placed: "pick", pickedDrawn: false })).toBe(
      "fit",
    );
    // A fit or a kept view never asks about the picked node.
    expect(reframeFor({ ...at, placed: "fit", pickedDrawn: false })).toBe(
      "fit",
    );
    expect(reframeFor({ ...at, placed: "moved", pickedDrawn: false })).toBe(
      "keep",
    );
    expect(
      reframeFor({ ...at, now: at.last, placed: "pick", pickedDrawn: false }),
    ).toBe("none");
  });

  it("does nothing for the same size and band, or while a layout runs", () => {
    for (const placed of ["fit", "moved", "pick"] as const) {
      expect(reframeFor({ ...at, now: at.last, placed }), placed).toBe("none");
      expect(reframeFor({ ...at, settled: false, placed }), placed).toBe(
        "none",
      );
    }
  });

  it("keys a frame by the canvas's size and the band", () => {
    expect(frameKey(500.4, 400, "narrow")).toBe("500x400:narrow");
    expect(frameKey(500, 400, "wide")).not.toBe(frameKey(500, 400, "narrow"));
  });
});

describe("the pick a selection keeps", () => {
  const pick = { placed: "pick", picked: "A" } as const;

  it("leaves the pick when another node is selected, so a resize never jumps back to the old pick", () => {
    expect(pickAfterSelect(pick, "A", "B")).toEqual({
      placed: "moved",
      picked: null,
    });
    // A node picked from a pinned chain is selected before it is drawn.
    expect(pickAfterSelect(pick, null, "B")).toEqual({
      placed: "moved",
      picked: null,
    });
    expect(pickAfterSelect(pick, "A", null)).toEqual({
      placed: "moved",
      picked: null,
    });
  });

  it("keeps the pick while the picked node is the selection, or the selection did not change", () => {
    expect(pickAfterSelect(pick, null, "A")).toEqual(pick);
    expect(pickAfterSelect(pick, "B", "A")).toEqual(pick);
    expect(pickAfterSelect(pick, "A", "A")).toEqual(pick);
    // The pick came first and its selection renders next: no change seen yet.
    expect(pickAfterSelect(pick, "B", "B")).toEqual(pick);
  });

  it("leaves a fit or a moved camera as it is", () => {
    for (const placed of ["fit", "moved"] as const) {
      const hold = { placed, picked: null };
      expect(pickAfterSelect(hold, "A", "B"), placed).toEqual(hold);
    }
  });
});

describe("the camera once the selection is cleared", () => {
  it("frames the whole graph again, once: only on the step from a selection to none", () => {
    // The second Escape clears what the first left selected.
    const once = escapeStep(selected("B"));
    expect(once).toEqual(EMPTY_STAGE);
    expect(refitsOnClear("B", once?.selection ?? null)).toBe(true);
    expect(refitsOnClear(null, null)).toBe(false);
    expect(refitsOnClear("B", "B")).toBe(false);
    expect(refitsOnClear("B", "C")).toBe(false);
    expect(refitsOnClear(null, "B")).toBe(false);
  });
});

describe("the zoom of a pick", () => {
  const REM = 16;

  it("is the pick zoom, 3, on a canvas 30rem wide or wider", () => {
    expect(PICK_ZOOM).toBe(3);
    expect(pickZoom(480, REM, MAX_ZOOM)).toBe(3);
    expect(pickZoom(1177, REM, MAX_ZOOM)).toBe(3);
  });

  it("is less in proportion on the phone's narrower canvas, never more than the pick zoom", () => {
    const phone = pickZoom(269, REM, MAX_ZOOM);
    expect(phone).toBeCloseTo((3 * 269) / 480, 6);
    expect(phone).toBeLessThan(PICK_ZOOM);
    // Larger text makes the same pixels fewer rem: a smaller zoom still.
    expect(pickZoom(269, 20, MAX_ZOOM)).toBeLessThan(phone);
  });

  it("never passes the zoom ceiling, and a canvas with no size takes the pick zoom", () => {
    expect(pickZoom(480, REM, 2)).toBe(2);
    expect(pickZoom(0, REM, MAX_ZOOM)).toBe(PICK_ZOOM);
  });
});

describe("a pinned chain on the phone", () => {
  const W = 269;
  const H = 600;

  it("fills the part of the canvas above the pinned sheet, a few close points too", () => {
    const view = fitFrame(
      {
        width: W,
        height: H,
        pxPerUnitAtZoom1: 1,
        maxZoom: MAX_ZOOM,
        reserveBelow: 1,
        reserveShare: PHONE_PINNED_SHARE,
      },
      24,
    );
    // Three points 18 units apart from end to end: at zoom 1, 18 px.
    const box = fitTarget(
      { pointSizes: [1, 1, 1], positions: [0, 0, 9, 3, 18, 0] },
      view,
    );
    const pad = fitPadding(view.padding ?? 0, view);
    // The zoom cosmos.gl's fit takes for that box and padding.
    const zoom = Math.min(
      (W * (1 - 2 * pad)) / (box[2] - box[0]),
      (H * (1 - 2 * pad)) / (box[3] - box[1]),
    );
    // The chain spans the free width less its margins, not a clump.
    expect(18 * zoom).toBeGreaterThan((W - 2 * 24) * 0.9);
    expect(zoom).toBeLessThanOrEqual(MAX_ZOOM);
  });
});

describe("the names near a pick", () => {
  const W = 269;
  const H = 600;
  const OPEN: SheetView = {
    width: W,
    height: H,
    covered: { top: 0, right: 0, bottom: 0, left: 0 },
    marginPx: 24,
  };
  const CENTRE = { x: W / 2, y: H / 2 };

  /** Where a name's box lies on screen at `zoom`. */
  function placed(
    name: NearName,
    zoom: number,
    kx = 1,
    ky = 1,
    target = CENTRE,
  ): { left: number; right: number; top: number; bottom: number } {
    const x = target.x + name.dx * kx * zoom;
    const y = target.y + name.dy * ky * zoom;
    return {
      left: x - name.widthPx / 2,
      right: x + name.widthPx / 2,
      top: y - name.heightPx,
      bottom: y,
    };
  }

  it("keeps the pick zoom when every name already lies inside", () => {
    const names: NearName[] = [
      { dx: 0, dy: 0, widthPx: 60, heightPx: 24 },
      { dx: 20, dy: 10, widthPx: 60, heightPx: 24 },
    ];
    expect(pickZoomForNames(1.7, CENTRE, names, OPEN, 1, 1)).toBe(1.7);
  });

  it("eases out until the name of a neighbour at the right edge lies inside", () => {
    const near: NearName = { dx: 60, dy: 0, widthPx: 100, heightPx: 24 };
    // At the pick zoom the name runs past the right edge.
    expect(placed(near, 1.7).right).toBeGreaterThan(W);
    const zoom = pickZoomForNames(
      1.7,
      CENTRE,
      [{ dx: 0, dy: 0, widthPx: 80, heightPx: 24 }, near],
      OPEN,
      1,
      1,
    );
    expect(zoom).toBeLessThan(1.7);
    expect(placed(near, zoom).right).toBeLessThanOrEqual(W + 1e-9);
    expect(placed(near, zoom).left).toBeGreaterThanOrEqual(0);
  });

  it("follows the axis's direction, and keeps names above the sheet", () => {
    const sheet: SheetView = {
      ...OPEN,
      covered: { top: 0, right: 0, bottom: PHONE_SHEET_SHARE, left: 0 },
    };
    const target = { x: W / 2, y: (H * (1 - PHONE_SHEET_SHARE)) / 2 };
    // Space x grows left and space y grows up the screen.
    const names: NearName[] = [
      { dx: 50, dy: 0, widthPx: 90, heightPx: 20 },
      { dx: 0, dy: -100, widthPx: 40, heightPx: 20 },
    ];
    const zoom = pickZoomForNames(3, target, names, sheet, -1, -1);
    expect(zoom).toBeLessThan(3);
    const left = placed(names[0], zoom, -1, -1, target);
    expect(left.left).toBeGreaterThanOrEqual(-1e-9);
    const low = placed(names[1], zoom, -1, -1, target);
    expect(low.bottom).toBeLessThanOrEqual(
      H * (1 - PHONE_SHEET_SHARE) - 24 + 1e-9,
    );
  });

  it("leaves a name wider than any room alone, never zooming out to nothing", () => {
    const names: NearName[] = [
      { dx: 0, dy: 0, widthPx: 400, heightPx: 24 },
      { dx: 10, dy: 0, widthPx: 300, heightPx: 24 },
    ];
    expect(pickZoomForNames(1.7, CENTRE, names, OPEN, 1, 1)).toBe(1.7);
  });
});

describe("the floor under a pick's zoom", () => {
  const W = 800;
  const H = 600;
  const OPEN: SheetView = {
    width: W,
    height: H,
    covered: { top: 0, right: 0, bottom: 0, left: 0 },
    marginPx: 24,
  };
  const CENTRE = { x: W / 2, y: H / 2 };

  it("is never above the pick zoom, never below its share of it", () => {
    // The camera was far out and the whole graph fits only far out: the
    // share of the pick zoom holds.
    expect(pickZoomFloor(3, 0.2, 0.1)).toBe(3 * PICK_ZOOM_FLOOR_SHARE);
    // The camera was near the pick zoom already: the zoom before the pick
    // and the fit of the whole graph are both higher than the share, and
    // the smaller of them holds.
    expect(pickZoomFloor(3, 2.6, 2.8)).toBe(2.6);
    expect(pickZoomFloor(3, 2.9, 2.4)).toBe(2.4);
    // Both above the pick zoom: the floor is the pick zoom itself.
    expect(pickZoomFloor(3, 5, 4)).toBe(3);
    // An unknown zoom before the pick or fit leaves the share.
    expect(pickZoomFloor(3, Number.NaN, Number.POSITIVE_INFINITY)).toBe(
      3 * PICK_ZOOM_FLOOR_SHARE,
    );
  });

  it("stops one far name from taking the camera out past the floor", () => {
    const far: NearName = { dx: 2000, dy: 0, widthPx: 60, heightPx: 20 };
    const own: NearName = {
      dx: 0,
      dy: 0,
      widthPx: 60,
      heightPx: 20,
      own: true,
    };
    // With no floor the far name takes the zoom almost to nothing.
    expect(pickZoomForNames(3, CENTRE, [own, far], OPEN, 1, 1)).toBeLessThan(
      0.25,
    );
    const floor = pickZoomFloor(3, 0.4, 0.3);
    expect(pickZoomForNames(3, CENTRE, [own, far], OPEN, 1, 1, floor)).toBe(
      floor,
    );
  });

  it("keeps a hub's pick near the pick zoom, however wide its names spread", () => {
    const own: NearName = {
      dx: 0,
      dy: 0,
      widthPx: 80,
      heightPx: 20,
      own: true,
    };
    const names: NearName[] = [own];
    for (let i = 0; i < 23; i += 1) {
      const angle = (i / 23) * Math.PI * 2;
      names.push({
        dx: Math.cos(angle) * (300 + i * 40),
        dy: Math.sin(angle) * (300 + i * 40),
        widthPx: 90,
        heightPx: 20,
      });
    }
    const floor = pickZoomFloor(3, 1, 0.05);
    const zoom = pickZoomForNames(3, CENTRE, names, OPEN, 1, 1, floor);
    expect(zoom).toBeGreaterThanOrEqual(floor);
    expect(zoom).toBeGreaterThanOrEqual(3 * PICK_ZOOM_FLOOR_SHARE);
  });

  it("is the zoom at which the drawn points span the part left free", () => {
    const scene = {
      pointSizes: [1, 1, 0],
      positions: [0, 0, 100, 50, 9000, 9000],
    };
    // Nothing is covered, so the canvas's own edges keep no margin: 800
    // wide over 100 units needs less zoom than 600 high over 50.
    expect(fitAllZoom(scene, OPEN, 1, 1)).toBeCloseTo(W / 100);
    expect(fitAllZoom({ pointSizes: [1], positions: [5, 5] }, OPEN, 1, 1)).toBe(
      Number.POSITIVE_INFINITY,
    );
  });

  it("centres a wide lit chain's names on the part left free, keeping the picked name inside", () => {
    const own: NearName = {
      dx: 0,
      dy: 0,
      widthPx: 80,
      heightPx: 20,
      own: true,
    };
    // Every neighbour lies to the right, past the canvas's edge at this zoom.
    const names: NearName[] = [
      own,
      { dx: 300, dy: 0, widthPx: 80, heightPx: 20 },
      { dx: 500, dy: 0, widthPx: 80, heightPx: 20 },
    ];
    const zoom = 1.5;
    const shift = pickShift(zoom, CENTRE, names, OPEN, 1, 1);
    // The box runs from -40 to 500 x 1.5 + 40 = 790 around the picked point:
    // centred, the picked point moves left.
    expect(shift.x).toBeLessThan(0);
    expect(shift.y).toBe(0);
    // Nothing covers the canvas, so its own left edge keeps no margin.
    const picked = CENTRE.x + shift.x;
    expect(picked - 40).toBeGreaterThanOrEqual(-1e-9);
    expect(picked + 750 + 40).toBeGreaterThan(W);
    // Names that already fit move nothing.
    const near: NearName[] = [
      own,
      { dx: 50, dy: 0, widthPx: 80, heightPx: 20 },
    ];
    expect(pickShift(zoom, CENTRE, near, OPEN, 1, 1)).toEqual({ x: 0, y: 0 });
  });
});

describe("room at the edges for the names over the points", () => {
  it("names the framed points of least and most x", () => {
    const scene = {
      pointSizes: [1, 0, 1, 1],
      positions: [5, 0, -100, 0, -3, 1, 9, 2],
    };
    // Point 1 is not framed, so it is not the leftmost.
    expect(edgePoints(scene)).toEqual([2, 3]);
    expect(edgePoints({ pointSizes: [1], positions: [0, 0] })).toEqual([0]);
    expect(edgePoints({ pointSizes: [0], positions: [0, 0] })).toEqual([]);
  });

  it("keeps half the widest name plus half the margin at the left and right", () => {
    expect(labelSideMarginPx(24, [], 800)).toBe(24);
    expect(labelSideMarginPx(24, [20], 800)).toBe(24);
    expect(labelSideMarginPx(24, [120, 200], 800)).toBe(100 + 12);
  });

  it("never takes more than a quarter of the canvas on each side", () => {
    expect(MAX_LABEL_SIDE_SHARE).toBe(0.25);
    expect(labelSideMarginPx(24, [224], 269)).toBeCloseTo(269 * 0.25, 6);
  });

  it("is a fit's least padding at the left and right, the margin above and below", () => {
    const view: FrameView = {
      width: 800,
      height: 600,
      pxPerUnitAtZoom1: 1,
      maxZoom: MAX_ZOOM,
    };
    const frame = fitFrame(view, 24, 112);
    expect(frame.padding).toBeCloseTo(112 / 800, 6);
    // With no name wider than the margin the padding is the margin's.
    expect(fitFrame(view, 24).padding).toBeCloseTo(24 / 600, 6);
  });
});
