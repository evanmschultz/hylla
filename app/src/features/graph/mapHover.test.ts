import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  createMapHover,
  type MapHoverPoint,
  mapHoverPlace,
  mapHoverWords,
  moveFromOver,
  restingPointer,
} from "./mapHover";
import { toGraphology } from "./toGraphology";

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

/** A pointer event as the renderer passes it on. */
const pointer = (pointerType: string, buttons = 0) => ({
  pointerType,
  buttons,
});

describe("restingPointer", () => {
  it("names a mouse or a pen with no button down, and nothing else", () => {
    const cases: [string, unknown, string | null][] = [
      ["a resting mouse", pointer("mouse"), "mouse"],
      ["a resting pen", pointer("pen"), "pen"],
      ["a finger", pointer("touch"), null],
      ["a mouse with a button down", pointer("mouse", 1), null],
      ["a pen pressed", pointer("pen", 1), null],
      ["a zoom's event", { sourceEvent: pointer("mouse") }, null],
      ["no event", undefined, null],
      ["null", null, null],
    ];
    for (const [name, event, type] of cases) {
      expect(restingPointer(event), name).toBe(type);
    }
  });
});

describe("moveFromOver", () => {
  const over = (init: Record<string, unknown>) => ({
    pointerType: "mouse",
    buttons: 0,
    isPrimary: true,
    clientX: 120,
    clientY: 80,
    ...init,
  });

  it("sends a resting pointer's arrival on as a move at the same spot, and nothing else", () => {
    const cases: [string, Record<string, unknown>, boolean][] = [
      ["a resting mouse", over({}), true],
      ["a resting pen", over({ pointerType: "pen" }), true],
      ["a finger", over({ pointerType: "touch" }), false],
      ["a mouse with a button down", over({ buttons: 1 }), false],
      ["a second pointer", over({ isPrimary: false }), false],
      ["no place given", over({ clientX: undefined }), false],
    ];
    for (const [name, event, sent] of cases) {
      const move = moveFromOver(event);
      expect(move !== null, name).toBe(sent);
      if (move === null) continue;
      expect(move, name).toEqual({
        bubbles: true,
        cancelable: false,
        isPrimary: true,
        pointerType: event.pointerType,
        buttons: 0,
        clientX: 120,
        clientY: 80,
      });
    }
  });
});

describe("createMapHover", () => {
  const at = (id: string): MapHoverPoint => ({
    id,
    index: id.charCodeAt(0),
    position: [id.charCodeAt(0), 2],
  });

  it("shows a point's box only after a resting pointer stays on it, as the table says", () => {
    type Step =
      | { at: "over"; id: string; event?: unknown }
      | { at: "wait"; ms: number }
      | { at: "still"; still: boolean }
      | { at: "clear" };
    const cases: { name: string; steps: Step[]; log: string[] }[] = [
      {
        name: "99 ms is not a rest",
        steps: [
          { at: "over", id: "a" },
          { at: "wait", ms: 99 },
        ],
        log: [],
      },
      {
        name: "100 ms is",
        steps: [
          { at: "over", id: "a" },
          { at: "wait", ms: 100 },
        ],
        log: ["a"],
      },
      {
        name: "a pen rests too",
        steps: [
          { at: "over", id: "a", event: pointer("pen") },
          { at: "wait", ms: 100 },
        ],
        log: ["a"],
      },
      {
        name: "a finger never does",
        steps: [
          { at: "over", id: "a", event: pointer("touch") },
          { at: "wait", ms: 500 },
        ],
        log: [],
      },
      {
        name: "a pressed mouse never does",
        steps: [
          { at: "over", id: "a", event: pointer("mouse", 1) },
          { at: "wait", ms: 500 },
        ],
        log: [],
      },
      {
        name: "a point a zoom brought under the pointer does not",
        steps: [
          { at: "over", id: "a", event: { sourceEvent: pointer("mouse") } },
          { at: "wait", ms: 500 },
        ],
        log: [],
      },
      {
        name: "nothing rests while the points still move",
        steps: [
          { at: "still", still: false },
          { at: "over", id: "a" },
          { at: "wait", ms: 500 },
        ],
        log: [],
      },
      {
        name: "another point hides the shown box at once and shows its own after the rest",
        steps: [
          { at: "over", id: "a" },
          { at: "wait", ms: 100 },
          { at: "over", id: "b" },
          { at: "wait", ms: 99 },
          { at: "wait", ms: 1 },
        ],
        log: ["a", "-", "b"],
      },
      {
        name: "clear before the rest shows nothing",
        steps: [
          { at: "over", id: "a" },
          { at: "wait", ms: 50 },
          { at: "clear" },
          { at: "wait", ms: 500 },
        ],
        log: [],
      },
      {
        name: "clear hides a shown box",
        steps: [
          { at: "over", id: "a" },
          { at: "wait", ms: 100 },
          { at: "clear" },
        ],
        log: ["a", "-"],
      },
      {
        name: "a finger leaves a shown box as it is",
        steps: [
          { at: "over", id: "a" },
          { at: "wait", ms: 100 },
          { at: "over", id: "b", event: pointer("touch") },
          { at: "wait", ms: 500 },
        ],
        log: ["a"],
      },
    ];
    for (const c of cases) {
      let still = true;
      const log: string[] = [];
      const hover = createMapHover(
        (point) => log.push(point?.id ?? "-"),
        () => still,
      );
      for (const step of c.steps) {
        if (step.at === "over")
          hover.over(at(step.id), step.event ?? pointer("mouse"));
        else if (step.at === "wait") vi.advanceTimersByTime(step.ms);
        else if (step.at === "still") still = step.still;
        else hover.clear();
      }
      expect(log, c.name).toEqual(c.log);
      hover.clear();
      expect(vi.getTimerCount(), c.name).toBe(0);
    }
  });

  it("shows the point the pointer rests on, with its index and place", () => {
    const shown: (MapHoverPoint | null)[] = [];
    const hover = createMapHover(
      (point) => shown.push(point),
      () => true,
    );
    hover.over(at("a"), pointer("mouse"));
    vi.advanceTimersByTime(100);
    expect(shown).toEqual([at("a")]);
    expect(hover.shown()).toEqual(at("a"));
    hover.clear();
    expect(shown).toEqual([at("a"), null]);
    expect(hover.shown()).toBeNull();
  });
});

describe("mapHoverPlace", () => {
  type Rect = { left: number; top: number; right: number; bottom: number };
  const room = { w: 800, h: 600 };
  const size = { w: 160, h: 48 };
  const gap = 8;
  /** A dot of radius 4 at x, y, as its square on screen. */
  const dot = (x: number, y: number): Rect => ({
    left: x - 4,
    top: y - 4,
    right: x + 4,
    bottom: y + 4,
  });
  const overlaps = (a: Rect, b: Rect) =>
    a.left < b.right &&
    b.left < a.right &&
    a.top < b.bottom &&
    b.top < a.bottom;
  /** The info box as the narrow band puts it: a sheet over the lower part. */
  const sheet: Rect = { left: 0, top: 380, right: 800, bottom: 600 };
  /** The info box as the wide band puts it: a column at the right. */
  const column: Rect = { left: 520, top: 0, right: 800, bottom: 600 };

  it("keeps the box inside the canvas, off its dot and never under the info box", () => {
    const dots: [string, Rect][] = [
      ["near the left edge", dot(6, 200)],
      ["near the right edge", dot(794, 200)],
      ["near the top edge", dot(300, 6)],
      ["near the bottom edge", dot(300, 594)],
      ["in the top left corner", dot(6, 6)],
      ["in the bottom right corner", dot(794, 594)],
      ["in the middle", dot(400, 300)],
      ["just above the sheet", dot(400, 372)],
      ["just left of the column", dot(512, 300)],
      ["at the column's lower left", dot(512, 594)],
    ];
    const boxes: [string, Rect | null][] = [
      ["no info box", null],
      ["the sheet", sheet],
      ["the column", column],
    ];
    for (const [boxName, cover] of boxes) {
      for (const [dotName, target] of dots) {
        // A dot the info box covers takes no pointer: it never rests.
        if (cover !== null && overlaps(target, cover)) continue;
        const name = `${dotName}, ${boxName}`;
        const at = mapHoverPlace(target, size, room, gap, cover);
        const box = {
          left: at.left,
          top: at.top,
          right: at.left + size.w,
          bottom: at.top + size.h,
        };
        expect(box.left, name).toBeGreaterThanOrEqual(0);
        expect(box.top, name).toBeGreaterThanOrEqual(0);
        expect(box.right, name).toBeLessThanOrEqual(room.w);
        expect(box.bottom, name).toBeLessThanOrEqual(room.h);
        expect(overlaps(box, target), name).toBe(false);
        if (cover !== null) expect(overlaps(box, cover), name).toBe(false);
      }
    }
  });

  it("keeps the dot clear when no free part holds the box off it", () => {
    // A narrow canvas whose sheet leaves a short band above it, and a box of
    // two lines: no free part holds the box off its dot, so it may cross the
    // sheet's margin, never the dot.
    const narrow = { w: 320, h: 640 };
    const tall = { w: 160, h: 64 };
    const target = dot(160, 48);
    const cover: Rect = { left: 0, top: 96, right: 320, bottom: 640 };
    const at = mapHoverPlace(target, tall, narrow, gap, cover);
    const box = {
      left: at.left,
      top: at.top,
      right: at.left + tall.w,
      bottom: at.top + tall.h,
    };
    expect(overlaps(box, target)).toBe(false);
    expect(box.left).toBeGreaterThanOrEqual(0);
    expect(box.top).toBeGreaterThanOrEqual(0);
    expect(box.right).toBeLessThanOrEqual(narrow.w);
    expect(box.bottom).toBeLessThanOrEqual(narrow.h);
  });

  it("lets the box overlap the info box least when no free part holds it", () => {
    // A narrow canvas whose sheet leaves a band too short for the box and
    // its margins. Each case names the most of the box the sheet may cover.
    const narrow = { w: 320, h: 640 };
    const tall = { w: 160, h: 64 };
    const band: Rect = { left: 0, top: 70, right: 320, bottom: 640 };
    const cases: [string, Rect, Rect, number][] = [
      // Over the whole canvas the box would stand at the dot's top, 50 rows
      // into the sheet; in the band it crosses the sheet by 2 rows.
      ["a dot low in the band", dot(40, 60), band, 2 * tall.w],
      ["a dot high in the band", dot(40, 12), band, 2 * tall.w],
    ];
    const area = (a: Rect, b: Rect) =>
      Math.max(0, Math.min(a.right, b.right) - Math.max(a.left, b.left)) *
      Math.max(0, Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top));
    for (const [name, target, cover, most] of cases) {
      const at = mapHoverPlace(target, tall, narrow, gap, cover);
      const box = {
        left: at.left,
        top: at.top,
        right: at.left + tall.w,
        bottom: at.top + tall.h,
      };
      expect(overlaps(box, target), name).toBe(false);
      expect(box.left, name).toBeGreaterThanOrEqual(0);
      expect(box.top, name).toBeGreaterThanOrEqual(0);
      expect(box.right, name).toBeLessThanOrEqual(narrow.w);
      expect(box.bottom, name).toBeLessThanOrEqual(narrow.h);
      expect(area(box, cover), name).toBeLessThanOrEqual(most);
    }
  });

  it("places the box as the flow does while no info box is open", () => {
    const target = dot(300, 200);
    expect(mapHoverPlace(target, size, room, gap, null)).toEqual({
      left: target.right + gap,
      top: target.top,
    });
  });
});

describe("mapHoverWords", () => {
  const graph = toGraphology({
    nodes: [
      {
        id: "a@main/parse",
        name: "parse",
        kind: "code.function_item",
        has_children: false,
        enriched: true,
      },
      {
        id: "a@main/Lexer",
        name: "Lexer",
        kind: "code.struct_item",
        has_children: true,
        enriched: false,
      },
      {
        id: "a@main/blank",
        name: "  ",
        kind: "code.mod_item",
        has_children: false,
        enriched: true,
      },
      {
        id: "a@main/app/src/features/graph/a/very/long/path/to/its/file.ts",
        name: "app/src/features/graph/a/very/long/path/to/its/file.ts",
        kind: "code.file",
        has_children: false,
        enriched: true,
      },
    ],
    edges: [],
    node_total: 4,
    edge_total: 0,
    truncated: false,
    excluded: {
      nodes: 0,
      nodes_by_kind: {},
      edges_dangling_filtered: 0,
      edges_dangling_unresolved: 0,
      edges_left_out: 0,
    },
    concept_groups: [],
  });

  it("gives a node's whole name and its kind in words, as the flow's hover box does", () => {
    const cases: [string, { title: string; detail: string } | null][] = [
      ["a@main/parse", { title: "parse", detail: "function item" }],
      [
        "a@main/Lexer",
        { title: "Lexer", detail: "struct item · no summary yet" },
      ],
      ["a@main/blank", { title: "a@main/blank", detail: "mod item" }],
      [
        "a@main/app/src/features/graph/a/very/long/path/to/its/file.ts",
        {
          title: "app/src/features/graph/a/very/long/path/to/its/file.ts",
          detail: "file",
        },
      ],
      ["a@main/gone", null],
    ];
    for (const [id, words] of cases) {
      expect(mapHoverWords(graph, id), id).toEqual(words);
    }
  });
});
