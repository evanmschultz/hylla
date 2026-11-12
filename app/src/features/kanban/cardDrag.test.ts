import { describe, expect, it } from "vitest";
import {
  type DropColumn,
  dropPlace,
  edgeScroll,
  ghostBox,
  keyOrder,
  keyPlace,
  keysPlace,
  landIn,
  orderPosition,
  visibleColumns,
} from "./cardDrag";

// Found by the check on the real app: in a narrow board panel the ghost was
// kept inside the window only, and stuck out past the panel's left edge.
describe("ghostBox", () => {
  const panel = { left: 580, right: 800, top: 40, bottom: 560 };

  it("sits beside the pointer when the panel has room", () => {
    const wide = { left: 0, right: 1000, top: 0, bottom: 800 };
    expect(ghostBox(wide, 100, 200, 224, 40, 8)).toEqual({
      left: 108,
      top: 208,
      width: 224,
    });
  });

  it("narrows to a panel narrower than the ghost, inside both its sides", () => {
    const box = ghostBox(panel, 600, 300, 224, 40, 8);
    expect(box.width).toBe(204);
    expect(box.left).toBe(588);
  });

  it("never leaves the panel, whichever side the pointer goes past", () => {
    for (const [x, y] of [
      [0, 0],
      [2000, 2000],
      [560, 300],
      [790, 555],
    ]) {
      const box = ghostBox(panel, x, y, 224, 40, 8);
      expect(box.left).toBeGreaterThanOrEqual(panel.left + 8);
      expect(box.left + box.width).toBeLessThanOrEqual(panel.right - 8);
      expect(box.top).toBeGreaterThanOrEqual(panel.top + 8);
      expect(box.top + 40).toBeLessThanOrEqual(panel.bottom - 8);
    }
  });
});

const strip: DropColumn[] = [
  {
    name: "now",
    left: 0,
    right: 100,
    top: -10,
    bottom: 600,
    cards: [
      { id: "a", top: 0, bottom: 40, pinned: true },
      { id: "b", top: 50, bottom: 90, pinned: false },
      { id: "c", top: 100, bottom: 140, pinned: false },
    ],
  },
  { name: "later", left: 120, right: 220, top: -10, bottom: 600, cards: [] },
];

describe("dropPlace", () => {
  it("lands above the first card whose middle is below the pointer", () => {
    // "z" comes from another column.
    expect(dropPlace(strip, 50, 95, "z")).toEqual({
      column: "now",
      before: "c",
    });
  });

  it("lands at the end below every card, and in an empty column", () => {
    expect(dropPlace(strip, 50, 500, "b")).toEqual({
      column: "now",
      before: null,
    });
    expect(dropPlace(strip, 150, 10, "b")).toEqual({
      column: "later",
      before: null,
    });
  });

  it("skips the dragged card itself", () => {
    expect(dropPlace(strip, 50, 60, "b")).toEqual({
      column: "now",
      before: "c",
    });
  });

  it("never lands an unpinned card above a pinned one", () => {
    expect(dropPlace(strip, 50, 5, "c")).toEqual({
      column: "now",
      before: "b",
    });
  });

  it("a pinned card changes column only: it lands among the pinned, by activity", () => {
    expect(dropPlace(strip, 150, 10, "a")).toEqual({
      column: "later",
      before: null,
    });
  });

  it("is nowhere outside every column, so the drop is cancelled", () => {
    expect(dropPlace(strip, 110, 10, "b")).toBeNull();
    expect(dropPlace(strip, -5, 10, "b")).toBeNull();
  });

  // Entropy pass, real app: a card let go over the board's header row, above
  // a column, landed in that column.
  it("is nowhere above or below the columns, even in line with one", () => {
    expect(dropPlace(strip, 50, -30, "b")).toBeNull();
    expect(dropPlace(strip, 50, 700, "b")).toBeNull();
  });
});

// Real app: a card held over the side rail, right of the strip, kept the strip
// turning and landed in a column that was scrolled out of sight.
describe("visibleColumns", () => {
  const box = { left: 0, right: 160, top: 0, bottom: 500 };

  it("keeps only the part of each column the strip shows", () => {
    expect(
      visibleColumns(strip, box).map((c) => [c.name, c.left, c.right]),
    ).toEqual([
      ["now", 0, 100],
      ["later", 120, 160],
    ]);
    expect(visibleColumns(strip, box)[0]).toMatchObject({
      top: 0,
      bottom: 500,
    });
  });

  it("leaves out a column scrolled wholly out of the strip", () => {
    expect(
      visibleColumns(strip, { ...box, right: 110 }).map((c) => c.name),
    ).toEqual(["now"]);
  });

  it("takes no drop past the strip's edge, over a column it hides", () => {
    const shown = visibleColumns(strip, box);
    expect(dropPlace(shown, 190, 10, "b")).toBeNull();
    expect(dropPlace(shown, 150, 10, "b")).toEqual({
      column: "later",
      before: null,
    });
  });
});

describe("edgeScroll", () => {
  const box = { left: 0, right: 400, top: 0, bottom: 300 };

  it("turns the strip only while the pointer is in a band inside its side", () => {
    expect(edgeScroll(box, 10, 100, 48)).toBe(-1);
    expect(edgeScroll(box, 390, 100, 48)).toBe(1);
    expect(edgeScroll(box, 200, 100, 48)).toBe(0);
  });

  it("stops once the pointer leaves the strip, at a side or above or below", () => {
    expect(edgeScroll(box, 430, 100, 48)).toBe(0);
    expect(edgeScroll(box, -20, 100, 48)).toBe(0);
    expect(edgeScroll(box, 390, -5, 48)).toBe(0);
    expect(edgeScroll(box, 390, 320, 48)).toBe(0);
  });
});

describe("orderPosition", () => {
  const order = ["p", "a", "run-step", "b", "c"];

  it("is the place, in the column's whole order, of the card it lands above", () => {
    expect(orderPosition(order, "c", "a")).toBe(1);
    expect(orderPosition(order, "a", "c")).toBe(3);
  });

  it("is the end when it lands below every card", () => {
    expect(orderPosition(order, "a", null)).toBe(4);
    expect(orderPosition([], "x", null)).toBe(0);
  });

  it("is the end when the card it lands above is not in the order", () => {
    expect(orderPosition(order, "a", "unknown")).toBe(4);
  });
});

describe("keyPlace", () => {
  const columns = strip.map((c) => ({
    name: c.name,
    cards: c.cards.map(({ id, pinned }) => ({ id, pinned })),
  }));

  it("moves up and down within its column", () => {
    expect(keyPlace(columns, "c", "ArrowUp")).toEqual({
      column: "now",
      before: "b",
    });
    expect(keyPlace(columns, "b", "ArrowDown")).toEqual({
      column: "now",
      before: null,
    });
  });

  it("goes to the top of the next or last column, under its pinned cards", () => {
    expect(keyPlace(columns, "b", "ArrowRight")).toEqual({
      column: "later",
      before: null,
    });
    const back = [
      { name: "now", cards: [{ id: "a", pinned: true }] },
      { name: "later", cards: [{ id: "z", pinned: false }] },
    ];
    expect(keyPlace(back, "z", "ArrowLeft")).toEqual({
      column: "now",
      before: null,
    });
  });

  it("says nowhere at an edge, or above the pinned cards", () => {
    expect(keyPlace(columns, "b", "ArrowUp")).toBeNull();
    expect(keyPlace(columns, "c", "ArrowDown")).toBeNull();
    expect(keyPlace(columns, "b", "ArrowLeft")).toBeNull();
    expect(keyPlace(columns, "missing", "ArrowUp")).toBeNull();
  });

  it("moves a pinned card only among the columns, never within", () => {
    expect(keyPlace(columns, "a", "ArrowDown")).toBeNull();
    expect(keyPlace(columns, "a", "ArrowRight")).toEqual({
      column: "later",
      before: null,
    });
  });
});

describe("keysPlace", () => {
  const columns = [
    {
      name: "now",
      cards: [
        { id: "a", pinned: true },
        { id: "b", pinned: false },
        { id: "c", pinned: false },
        { id: "d", pinned: false },
      ],
    },
    { name: "later", cards: [{ id: "z", pinned: false }] },
  ];

  it("takes each press from where the one before left the card", () => {
    expect(keysPlace(columns, "d", ["ArrowUp", "ArrowUp"])).toEqual({
      column: "now",
      before: "b",
    });
    expect(
      keysPlace(columns, "d", ["ArrowUp", "ArrowRight", "ArrowLeft"]),
    ).toEqual({ column: "now", before: "b" });
  });

  it("goes on past a press that leads nowhere", () => {
    // Up three times stops under the pinned card; down then counts from there.
    expect(
      keysPlace(columns, "d", ["ArrowUp", "ArrowUp", "ArrowUp", "ArrowDown"]),
    ).toEqual({ column: "now", before: "c" });
  });

  it("names the place the card ends in, even where it started", () => {
    expect(keysPlace(columns, "c", ["ArrowUp", "ArrowDown"])).toEqual({
      column: "now",
      before: "d",
    });
  });

  it("is null when no press led anywhere", () => {
    expect(keysPlace(columns, "b", ["ArrowUp", "ArrowLeft"])).toBeNull();
    expect(keysPlace(columns, "missing", ["ArrowUp"])).toBeNull();
  });
});

describe("keyOrder", () => {
  // A column of 50 cards of which the board draws 40: keys work from all 50.
  const ids = Array.from({ length: 50 }, (_, i) => `k${i}`);
  const view = [
    {
      name: "now",
      boardCards: ids.map((id) => ({ id, pinned: id === "k0" })),
    },
    { name: "later", boardCards: [{ id: "z" }] },
  ];

  it("holds every card of each column, drawn or not, with its pin", () => {
    expect(keyOrder(view)).toEqual([
      {
        name: "now",
        cards: ids.map((id) => ({ id, pinned: id === "k0" })),
      },
      { name: "later", cards: [{ id: "z", pinned: false }] },
    ]);
  });

  it("moves a card past the drawn end to its place in the whole column", () => {
    const down = (n: number) =>
      keysPlace(keyOrder(view), "k28", Array(n).fill("ArrowDown"));
    for (let n = 13; n <= 20; n++)
      expect(down(n)).toEqual({ column: "now", before: `k${29 + n}` });
    // Only past the column's true last card is it the end.
    expect(down(21)).toEqual({ column: "now", before: null });
    expect(down(40)).toEqual({ column: "now", before: null });
  });
});

describe("landIn", () => {
  it("takes the card out of its place and puts it at the landing", () => {
    const columns = [
      { name: "now", cards: [{ id: "b", pinned: false }] },
      { name: "later", cards: [{ id: "z", pinned: false }] },
    ];
    expect(landIn(columns, "b", { column: "later", before: "z" })).toEqual([
      { name: "now", cards: [] },
      {
        name: "later",
        cards: [
          { id: "b", pinned: false },
          { id: "z", pinned: false },
        ],
      },
    ]);
  });
});
