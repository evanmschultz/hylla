/**
 * Which cards stand on the board's columns, how many sub-cards each card has
 * directly under it, and a parent's sub-cards counted by column (DL-665
 * items 1-2; developer, card "Board UI Fixes", 2026-11-12): pure, so every
 * edge is tried here, loops and deep chains included.
 */

import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla/types";
import { describe, expect, it } from "vitest";
import { childCounts, onBoardFace, subCardCounts } from "./board";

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

describe("onBoardFace", () => {
  it("stands only a card under no other on the board", () => {
    expect(onBoardFace(card("p", "ready"))).toBe(true);
    expect(onBoardFace(card("c", "done", "p"))).toBe(false);
  });

  it("keeps a sub-card off the board whatever its parent is: archived, missing or in a loop", () => {
    expect(onBoardFace(card("c", "done", "archived-parent"))).toBe(false);
    expect(onBoardFace(card("c", "done", "gone"))).toBe(false);
    const loop = [card("a", "ready", "b"), card("b", "done", "a")];
    expect(loop.filter(onBoardFace)).toEqual([]);
  });
});

describe("subCardCounts", () => {
  it("counts only the sub-cards directly under each card", () => {
    const b = board([
      card("p", "ready"),
      card("c1", "done", "p"),
      card("c2", "later", "p"),
      card("g", "ready", "c1"),
    ]);
    const n = subCardCounts(b);
    expect(n.get("p")).toBe(2);
    expect(n.get("c1")).toBe(1);
    expect(n.has("c2")).toBe(false);
    expect(n.has("g")).toBe(false);
  });

  it("does not count an archived sub-card", () => {
    const b = board(
      [card("p", "ready"), card("c", "done", "p")],
      [card("old", "done", "p", { archived: true })],
    );
    expect(subCardCounts(b).get("p")).toBe(1);
  });

  it("counts a deep chain one level at a time", () => {
    const chain = [card("c0", "ready")];
    for (let i = 1; i < 40; i++) chain.push(card(`c${i}`, "done", `c${i - 1}`));
    const n = subCardCounts(board(chain));
    expect(n.get("c0")).toBe(1);
    expect(n.get("c38")).toBe(1);
    expect(n.has("c39")).toBe(false);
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
