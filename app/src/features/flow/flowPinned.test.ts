import type { KanbanBoardGraph, KanbanGraphCard } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import { chainNodes, flowLinks, subFlowInput } from "./flowPinned";
import {
  BOARD_NOUNS,
  type FlowInput,
  fromBoard,
  pinnedWords,
} from "./fromBoard";
import { CODE_NOUNS } from "./fromCodeFlow";
import { EdgeKind, NO_LEVEL } from "./layout/levelLayout";

const card = (id: string): KanbanGraphCard => ({
  id,
  key: `key-${id}`,
  title: `Card ${id}`,
  column: "Ready",
  archived: false,
});

/**
 * a over b over c, and d over e; c waits on d, a waits on c, f waits on b;
 * g stands alone. One tie names a card the read lacks.
 */
const BOARD: KanbanBoardGraph = {
  cards: ["a", "b", "c", "d", "e", "f", "g"].map(card),
  edges: [
    { from: "b", to: "a", kind: "parent" },
    { from: "c", to: "b", kind: "parent" },
    { from: "e", to: "d", kind: "parent" },
    { from: "c", to: "d", kind: "wait" },
    { from: "a", to: "c", kind: "wait" },
    { from: "f", to: "b", kind: "wait" },
    { from: "x", to: "a", kind: "parent" },
  ],
  left_out: {
    cards: 0,
    not_shown: 0,
    ties_unread: false,
    links_elsewhere: 0,
    waits_elsewhere: 0,
    waits_out_of_sight: 0,
    duties_unreadable: 0,
    archived: 0,
    ties: 0,
  },
};

/** The graph's edges as "upper>lower:kind", by node id. */
const edgesOf = (input: FlowInput) =>
  input.edges.map((edge, k) => {
    const up = input.nodes[input.graph.upper[k]].id;
    const low = input.nodes[input.graph.lower[k]].id;
    const kind = input.graph.kind[k] === EdgeKind.wait ? "wait" : "level";
    return `${up}>${low}:${kind}:${edge.kind}`;
  });

describe("subFlowInput", () => {
  it("keeps exactly the pinned box's chain from the whole graph, for each box", () => {
    const full = fromBoard(BOARD);
    const links = flowLinks(full);
    // The chain goes up and down level ties only; waits join none.
    const chains: [string, string[]][] = [
      ["a", ["a", "b", "c"]],
      ["b", ["a", "b", "c"]],
      ["c", ["a", "b", "c"]],
      ["d", ["d", "e"]],
      ["e", ["d", "e"]],
      ["f", ["f"]],
      ["g", ["g"]],
    ];
    expect(full.nodes.map((n) => n.id)).toEqual(chains.map(([id]) => id));
    expect(chainNodes(links, "x")).toBeNull();
    for (const [id, chain] of chains) {
      const keep = chainNodes(links, id);
      expect(keep, id).toEqual(new Set(chain));
      const sub = subFlowInput(full, keep ?? new Set());
      expect(
        sub.input.nodes.map((n) => n.id),
        id,
      ).toEqual(chain);
      expect(sub.hidden, id).toBe(full.nodes.length - chain.length);
    }
  });

  it("remaps the edge ends, keeps their kinds and a wait only when both its ends stay", () => {
    const full = fromBoard(BOARD);
    const keep = chainNodes(flowLinks(full), "b");
    expect(keep).toEqual(new Set(["a", "b", "c"]));
    const { input, hidden } = subFlowInput(full, keep ?? new Set());
    expect(hidden).toBe(4);
    expect(edgesOf(input)).toEqual([
      "a>b:level:level",
      "b>c:level:level",
      "a>c:wait:wait",
    ]);
    expect(input.graph.width).toHaveLength(3);
    expect(input.graph.height).toHaveLength(3);
    expect(input.width).toBe(input.graph.width);
    expect(input.height).toBe(input.graph.height);
    expect(input.graph.kind).toHaveLength(3);
    // What the read could not draw stays said, as the read's.
    expect(input.dropped).toBe(full.dropped);
    expect(input.dropped).toBe(1);
    expect(input.whole).toBe(true);
    expect(input.focus).toBeNull();
  });

  it("keeps each box's group, order and block key with the box", () => {
    const width = new Float64Array(4).fill(220);
    const height = new Float64Array(4).fill(56);
    const grouped: FlowInput = {
      graph: {
        width,
        height,
        group: Int32Array.from([7, 8, 9, 10]),
        order: Float64Array.from([0.5, 1.5, 2.5, 3.5]),
        blockKey: Float64Array.from([40, 41, 42, 43]),
        upper: Int32Array.from([0]),
        lower: Int32Array.from([3]),
        kind: new Uint8Array(1).fill(EdgeKind.level),
      },
      width,
      height,
      nodes: ["p", "q", "r", "s"].map((id) => ({ id, title: id })),
      edges: [{ id: "p-s", kind: "level" }],
      focus: null,
      whole: true,
      dropped: 0,
    };
    const { input } = subFlowInput(grouped, new Set(["p", "s"]));
    expect([...(input.graph.group ?? [])]).toEqual([7, 10]);
    expect([...(input.graph.order ?? [])]).toEqual([0.5, 3.5]);
    expect([...(input.graph.blockKey ?? [])]).toEqual([40, 43]);
    expect(input.graph.level).toBeUndefined();
    expect(input.graph.tieRank).toBeUndefined();
  });

  it("makes given levels dense, so a code flow's chain has no empty band", () => {
    // p calls r over a gap of one column; q sits between them, on no chain of p.
    const width = new Float64Array(4).fill(220);
    const height = new Float64Array(4).fill(56);
    const code: FlowInput = {
      graph: {
        width,
        height,
        level: Int32Array.from([0, 1, 2, NO_LEVEL]),
        tieRank: Int32Array.from([3, 2, 1, 0]),
        upper: Int32Array.from([0, 1]),
        lower: Int32Array.from([2, 2]),
        kind: new Uint8Array(2).fill(EdgeKind.level),
      },
      width,
      height,
      nodes: ["p", "q", "r", "s"].map((id) => ({ id, title: id })),
      edges: [
        { id: "p-r", kind: "level" },
        { id: "q-r", kind: "level" },
      ],
      focus: "q",
      whole: false,
      dropped: 0,
    };
    const { input, hidden } = subFlowInput(code, new Set(["p", "r", "s"]));
    expect(hidden).toBe(1);
    expect([...(input.graph.level ?? [])]).toEqual([0, 1, NO_LEVEL]);
    expect([...(input.graph.tieRank ?? [])]).toEqual([2, 1, 0]);
    expect(edgesOf(input)).toEqual(["p>r:level:level"]);
    expect(input.focus).toBeNull();
    // Levels with no gap stay as they were.
    const dense = subFlowInput(code, new Set(["q", "r"]));
    expect([...(dense.input.graph.level ?? [])]).toEqual([0, 1]);
    expect(dense.input.focus).toBe("q");
  });
});

describe("pinnedWords", () => {
  it("says how many boxes the pin hides, in the flow's nouns", () => {
    expect(pinnedWords(12, BOARD_NOUNS)).toBe(
      "12 cards are outside the pinned chain and hidden.",
    );
    expect(pinnedWords(1, BOARD_NOUNS)).toBe(
      "1 card is outside the pinned chain and hidden.",
    );
    expect(pinnedWords(0, BOARD_NOUNS)).toBe(
      "Every card is in the pinned chain.",
    );
    expect(pinnedWords(5, CODE_NOUNS)).toBe(
      "5 nodes are outside the pinned chain and hidden.",
    );
    expect(pinnedWords(0, CODE_NOUNS)).toBe(
      "Every node is in the pinned chain.",
    );
  });
});
