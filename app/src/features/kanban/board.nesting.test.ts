/**
 * Which cards sit inside their parent, and a parent's sub-cards counted by
 * column (DL-665 items 1-2): pure, so every edge is tried here, loops and
 * deep chains included.
 */

import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla/types";
import { describe, expect, it } from "vitest";
import { childCounts, nestBoard } from "./board";

const card = (
  id: string,
  column: string,
  parent?: string,
  extra: Partial<KanbanFreeCard> = {},
): KanbanFreeCard => ({
  id,
  title: `Card ${id}`,
  column,
  branch: null,
  body: "",
  version: `${id}-v`,
  author: "orchestrator",
  created_seq: 1,
  topped_seq: 1,
  updated_seq: 1,
  comments: [],
  questions: [],
  outcomes: [],
  ...(parent === undefined ? {} : { parent }),
  ...extra,
});

const COLUMNS = [
  { name: "ready", label: "Ready", position: 0 },
  { name: "done", label: "Done", position: 1 },
  { name: "later", label: "Later", position: 2 },
];

function board(
  cards: KanbanFreeCard[],
  archived: KanbanFreeCard[] = [],
): KanbanBoard {
  return {
    columns: COLUMNS,
    runs: [],
    cards: [],
    free_cards: cards,
    archived_cards: archived,
  };
}

/** Nests over every card drawn, in every column. */
function nest(b: KanbanBoard, separate = false, drawn?: string[]) {
  const ids = new Set(drawn ?? b.free_cards.map((c) => c.id));
  return nestBoard(
    b,
    b.free_cards.filter((c) => ids.has(c.id)),
    ids,
    new Set(COLUMNS.map((c) => c.name)),
    separate,
  );
}

describe("nestBoard", () => {
  it("puts a sub-card inside its parent, whatever column each is in", () => {
    const b = board([card("p", "ready"), card("c", "done", "p")]);
    const n = nest(b);
    expect([...n.nested]).toEqual(["c"]);
    expect(n.inside.get("p")?.map((c) => c.id)).toEqual(["c"]);
    expect(n.parents.get("c")?.id).toBe("p");
  });

  it("also shows a sub-card as its own tile without removing its parent's row", () => {
    const b = board([card("p", "ready"), card("c", "done", "p")]);
    const n = nest(b, true);
    expect(n.nested.size).toBe(0);
    expect(n.inside.get("p")?.map((c) => c.id)).toEqual(["c"]);
    expect(n.parents.get("c")?.id).toBe("p");
    expect(n.children.get("p")?.map((c) => c.id)).toEqual(["c"]);
  });

  it("stands a sub-card on its own while its parent is filtered out or archived", () => {
    const filtered = board([card("p", "ready"), card("c", "done", "p")]);
    expect(nest(filtered, false, ["c"]).nested.size).toBe(0);
    const archived = board(
      [card("c", "done", "p")],
      [card("p", "ready", undefined, { archived: true })],
    );
    const n = nest(archived);
    expect(n.nested.size).toBe(0);
    expect(n.parents.get("c")?.title).toBe("Card p");
  });

  it("stands a sub-card on its own when its parent's column is not drawn", () => {
    const b = board([card("p", "later"), card("c", "ready", "p")]);
    const ids = new Set(["p", "c"]);
    const n = nestBoard(b, b.free_cards, ids, new Set(["ready"]), false);
    expect(n.nested.size).toBe(0);
  });

  it("nests a deep chain level by level, under the one tile at its top", () => {
    const chain = [card("c0", "ready")];
    for (let i = 1; i < 40; i++) chain.push(card(`c${i}`, "done", `c${i - 1}`));
    const n = nest(board(chain));
    expect(n.nested.size).toBe(39);
    expect(n.nested.has("c0")).toBe(false);
    expect(n.inside.get("c38")?.map((c) => c.id)).toEqual(["c39"]);
  });

  it("draws every card of a stored loop once: one stands as the tile, never all are lost", () => {
    const b = board([card("a", "ready", "b"), card("b", "done", "a")]);
    const n = nest(b);
    expect(n.nested.size).toBe(1);
    const tile = ["a", "b"].find((id) => !n.nested.has(id));
    expect(tile).toBeDefined();
    const three = board([
      card("x", "ready", "z"),
      card("y", "ready", "x"),
      card("z", "ready", "y"),
    ]);
    expect(nest(three).nested.size).toBe(2);
  });

  it("names a parent missing from the board as no parent, and nests nothing under it", () => {
    const n = nest(board([card("c", "ready", "gone")]));
    expect(n.parents.has("c")).toBe(false);
    expect(n.nested.size).toBe(0);
  });
});

describe("childCounts", () => {
  it("counts by column in the columns' order, an undeclared column last by its id", () => {
    const kids = [
      card("a", "done"),
      card("b", "ready"),
      card("c", "done"),
      card("d", "zz_unknown"),
    ];
    expect(childCounts(COLUMNS, kids)).toEqual([
      { column: "ready", label: "Ready", count: 1 },
      { column: "done", label: "Done", count: 2 },
      { column: "zz_unknown", label: "Zz unknown", count: 1 },
    ]);
    expect(childCounts(COLUMNS, [])).toEqual([]);
  });
});
