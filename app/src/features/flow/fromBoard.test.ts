import type {
  KanbanBoardGraph,
  KanbanCardEdge,
  KanbanCardGraph,
  KanbanGraphCard,
} from "@/lib/hylla";
import { describe, expect, it, vi } from "vitest";
import {
  type FlowRead,
  fromBoard,
  leftOutWords,
  narrowRead,
  shownWords,
} from "./fromBoard";
import { levelLayout } from "./layout/levelLayout";

const NONE_LEFT = {
  cards: 0,
  not_shown: 0,
  ties_unread: false,
  links_elsewhere: 0,
  waits_elsewhere: 0,
  waits_out_of_sight: 0,
  duties_unreadable: 0,
  archived: 0,
  ties: 0,
};

function card(
  id: string,
  over: Partial<KanbanGraphCard> = {},
): KanbanGraphCard {
  return {
    id,
    key: `key-${id}`,
    title: `Card ${id}`,
    column: "Ready",
    archived: false,
    ...over,
  };
}

function read(
  cards: KanbanGraphCard[],
  edges: KanbanCardEdge[],
): KanbanCardGraph {
  return { cards, edges, waits_on_focus: "not_read", left_out: NONE_LEFT };
}

/** The same cards and edges as the whole board's read, which has no focus. */
function wholeBoard(g: KanbanCardGraph): KanbanBoardGraph {
  return { cards: g.cards, edges: g.edges, left_out: g.left_out };
}

/** Each box's level after a real layout of the mapped graph, by card id. */
function levels(g: KanbanCardGraph): Map<string, number> {
  const input = fromBoard(g);
  const laid = levelLayout(input.graph);
  return new Map(input.nodes.map((n, i) => [n.id, laid.level[i]]));
}

describe("fromBoard", () => {
  it("maps each board shape to boxes and edges with the goal up", () => {
    const cases: {
      name: string;
      graph: KanbanCardGraph;
      nodes: string[];
      edges: {
        id: string;
        kind: "level" | "wait";
        upper: string;
        lower: string;
        count?: number;
      }[];
      dropped: number;
    }[] = [
      {
        name: "an empty board",
        graph: read([], []),
        nodes: [],
        edges: [],
        dropped: 0,
      },
      {
        name: "a card with no links",
        graph: read([card("a")], []),
        nodes: ["a"],
        edges: [],
        dropped: 0,
      },
      {
        name: "a parent and its sub-cards",
        graph: read(
          [card("p"), card("s1"), card("s2")],
          [
            { from: "s1", to: "p", kind: "parent" },
            { from: "s2", to: "p", kind: "parent" },
          ],
        ),
        nodes: ["p", "s1", "s2"],
        edges: [
          { id: "parent:s1->p", kind: "level", upper: "p", lower: "s1" },
          { id: "parent:s2->p", kind: "level", upper: "p", lower: "s2" },
        ],
        dropped: 0,
      },
      {
        name: "links in and out",
        graph: read(
          [card("f"), card("in"), card("out")],
          [
            { from: "in", to: "f", kind: "link", entry: "e1" },
            { from: "f", to: "out", kind: "link" },
          ],
        ),
        nodes: ["f", "in", "out"],
        edges: [
          { id: "link:in->f", kind: "level", upper: "in", lower: "f" },
          { id: "link:f->out", kind: "level", upper: "f", lower: "out" },
        ],
        dropped: 0,
      },
      {
        name: "a cycle of links",
        graph: read(
          [card("a"), card("b"), card("c")],
          [
            { from: "a", to: "b", kind: "link" },
            { from: "b", to: "c", kind: "link" },
            { from: "c", to: "a", kind: "link" },
          ],
        ),
        nodes: ["a", "b", "c"],
        edges: [
          { id: "link:a->b", kind: "level", upper: "a", lower: "b" },
          { id: "link:b->c", kind: "level", upper: "b", lower: "c" },
          { id: "link:c->a", kind: "level", upper: "c", lower: "a" },
        ],
        dropped: 0,
      },
      {
        name: "a blocked-by is a wait edge",
        graph: read(
          [card("w"), card("on")],
          [{ from: "w", to: "on", kind: "wait" }],
        ),
        nodes: ["w", "on"],
        edges: [{ id: "wait:w->on", kind: "wait", upper: "w", lower: "on" }],
        dropped: 0,
      },
      {
        name: "an edge to a card outside the read is dropped, and a repeat adds its links to the edge",
        graph: read(
          [card("a"), card("b")],
          [
            { from: "a", to: "gone", kind: "link" },
            { from: "a", to: "b", kind: "link" },
            { from: "a", to: "b", kind: "link", entry: "e2", count: 2 },
          ],
        ),
        nodes: ["a", "b"],
        edges: [
          { id: "link:a->b", kind: "level", upper: "a", lower: "b", count: 3 },
        ],
        dropped: 1,
      },
      {
        name: "three links between two cards are one edge with count 3",
        graph: read(
          [card("a"), card("b")],
          [{ from: "a", to: "b", kind: "link", count: 3 }],
        ),
        nodes: ["a", "b"],
        edges: [
          { id: "link:a->b", kind: "level", upper: "a", lower: "b", count: 3 },
        ],
        dropped: 0,
      },
      {
        name: "one link gives no count",
        graph: read(
          [card("a"), card("b"), card("c")],
          [
            { from: "a", to: "b", kind: "link" },
            { from: "a", to: "c", kind: "link", count: 1 },
          ],
        ),
        nodes: ["a", "b", "c"],
        edges: [
          { id: "link:a->b", kind: "level", upper: "a", lower: "b" },
          { id: "link:a->c", kind: "level", upper: "a", lower: "c" },
        ],
        dropped: 0,
      },
    ];
    for (const c of cases) {
      for (const [as, g, focus] of [
        ["a card read", c.graph, c.nodes[0] ?? null],
        ["the whole board", wholeBoard(c.graph), null],
      ] as const) {
        const name = `${c.name}, as ${as}`;
        const out = fromBoard(g);
        const ids = out.nodes.map((n) => n.id);
        expect(ids, name).toEqual(c.nodes);
        expect(out.focus, name).toBe(focus);
        expect(out.whole, name).toBe(g !== c.graph);
        expect(out.dropped, name).toBe(c.dropped);
        expect(out.graph.width.length, name).toBe(c.nodes.length);
        expect(out.width.length, name).toBe(c.nodes.length);
        const got = out.edges.map((e, k) => ({
          id: e.id,
          kind: e.kind,
          upper: ids[out.graph.upper[k]],
          lower: ids[out.graph.lower[k]],
          ...(e.count === undefined ? {} : { count: e.count }),
        }));
        expect(got, name).toEqual(c.edges);
        expect(Array.from(out.graph.kind), name).toEqual(
          c.edges.map((e) => (e.kind === "wait" ? 1 : 0)),
        );
      }
    }
  });

  it("says each card's title, or its key, and its column", () => {
    const out = fromBoard(
      read(
        [
          card("a"),
          card("b", { title: null, column: null }),
          card("c", { archived: true, column: "Done" }),
        ],
        [],
      ),
    );
    expect(out.nodes).toEqual([
      { id: "a", title: "Card a", detail: "Ready" },
      { id: "b", title: "key-b", detail: "No column" },
      { id: "c", title: "Card c", detail: "Done · archived" },
    ]);
  });

  it("lays a parent before its sub-cards", () => {
    const at = levels(
      read(
        [card("s"), card("p"), card("g")],
        [
          { from: "s", to: "p", kind: "parent" },
          { from: "p", to: "g", kind: "parent" },
        ],
      ),
    );
    expect(at.get("g")).toBe(0);
    expect(at.get("p")).toBe(1);
    expect(at.get("s")).toBe(2);
  });

  it("never moves a box for a blocked-by", () => {
    const cards = [card("p"), card("s1"), card("s2"), card("x")];
    const ties: KanbanCardEdge[] = [
      { from: "s1", to: "p", kind: "parent" },
      { from: "s2", to: "p", kind: "parent" },
    ];
    const without = levelLayout(fromBoard(read(cards, ties)).graph);
    const waits: KanbanCardEdge[] = [
      ...ties,
      { from: "p", to: "s2", kind: "wait" },
      { from: "s1", to: "x", kind: "wait" },
      { from: "x", to: "p", kind: "wait" },
    ];
    const withWaits = levelLayout(fromBoard(read(cards, waits)).graph);
    expect(Array.from(withWaits.level)).toEqual(Array.from(without.level));
    expect(Array.from(withWaits.x)).toEqual(Array.from(without.x));
    expect(Array.from(withWaits.y)).toEqual(Array.from(without.y));
  });

  it("lays out a cycle of links without throwing", () => {
    const at = levels(
      read(
        [card("a"), card("b"), card("c")],
        [
          { from: "a", to: "b", kind: "link" },
          { from: "b", to: "c", kind: "link" },
          { from: "c", to: "a", kind: "link" },
        ],
      ),
    );
    expect(new Set(at.values()).size).toBe(3);
  });

  it("maps 2,000 cards and 5,997 edges, of a card read and of the whole board, with one lookup per card and three per edge", () => {
    const n = 2000;
    const cards = Array.from({ length: n }, (_, i) => card(`c${i}`));
    const edges: KanbanCardEdge[] = [];
    for (let i = 1; i < n; i += 1) {
      edges.push({
        from: `c${i}`,
        to: `c${Math.floor(i / 4)}`,
        kind: "parent",
      });
      edges.push({ from: `c${i}`, to: `c${(i * 7) % n}`, kind: "link" });
      edges.push({ from: `c${i}`, to: `c${(i * 13) % n}`, kind: "wait" });
    }
    expect(edges.length).toBe(5997);
    const reads: [string, FlowRead][] = [
      ["a card read", read(cards, edges)],
      ["the whole board", wholeBoard(read(cards, edges))],
    ];
    for (const [name, big] of reads) {
      const lookups = [
        vi.spyOn(Map.prototype, "get"),
        vi.spyOn(Map.prototype, "has"),
        vi.spyOn(Set.prototype, "has"),
      ];
      let out: ReturnType<typeof fromBoard>;
      let calls: number;
      try {
        out = fromBoard(big);
        calls = lookups.reduce((sum, spy) => sum + spy.mock.calls.length, 0);
      } finally {
        for (const spy of lookups) spy.mockRestore();
      }
      expect(calls, name).toBe(n + 3 * edges.length);
      expect(
        out.nodes.map((node) => node.id),
        name,
      ).toEqual(cards.map((c) => c.id));
      expect(out.dropped, name).toBe(0);
      expect(out.edges.length, name).toBe(edges.length);
      const ids = out.nodes.map((node) => node.id);
      edges.forEach((edge, k) => {
        const upperIsFrom = edge.kind !== "parent";
        expect(ids[out.graph.upper[k]], name).toBe(
          upperIsFrom ? edge.from : edge.to,
        );
        expect(ids[out.graph.lower[k]], name).toBe(
          upperIsFrom ? edge.to : edge.from,
        );
      });
    }
  });
});

describe("a box's column", () => {
  it("says the column by the words the columns show, and says no column in words", () => {
    const g = read(
      [card("a", { column: "in_progress" }), card("b", { column: null })],
      [],
    );
    const labels = new Map([["in_progress", "Running"]]);
    const label = (id: string) => labels.get(id) ?? id;
    expect(fromBoard(g, label).nodes.map((n) => n.detail)).toEqual([
      "Running",
      "No column",
    ]);
    expect(
      fromBoard(
        read([card("a", { column: "in_progress", archived: true })], []),
        label,
      ).nodes[0].detail,
    ).toBe("Running · archived");
    // With no labels given, the id is all there is to say.
    expect(fromBoard(g).nodes[0].detail).toBe("in_progress");
  });
});

describe("narrowRead", () => {
  it("keeps the cards named and the ties among them, and counts the cards it leaves out", () => {
    const g = read(
      [card("a"), card("b"), card("c"), card("d")],
      [
        { from: "b", to: "a", kind: "parent" },
        { from: "c", to: "b", kind: "parent" },
        { from: "d", to: "a", kind: "wait" },
        { from: "a", to: "gone", kind: "link" },
      ],
    );
    const cases: {
      name: string;
      keep: string[];
      cards: string[];
      edges: string[];
      left: number;
    }[] = [
      {
        name: "every card kept",
        keep: ["a", "b", "c", "d"],
        cards: ["a", "b", "c", "d"],
        edges: ["b>a", "c>b", "d>a", "a>gone"],
        left: 0,
      },
      {
        name: "one card of a chain left out",
        keep: ["a", "c", "d"],
        cards: ["a", "c", "d"],
        edges: ["d>a", "a>gone"],
        left: 1,
      },
      {
        name: "a kept id the read does not hold",
        keep: ["a", "zz"],
        cards: ["a"],
        edges: ["a>gone"],
        left: 3,
      },
      { name: "nothing kept", keep: [], cards: [], edges: [], left: 4 },
    ];
    for (const c of cases) {
      const out = narrowRead(g, new Set(c.keep));
      expect(
        out.read.cards.map((k) => k.id),
        c.name,
      ).toEqual(c.cards);
      expect(
        out.read.edges.map((e) => `${e.from}>${e.to}`),
        c.name,
      ).toEqual(c.edges);
      expect(out.left, c.name).toBe(c.left);
      // The read's own counts and kind are kept as they were.
      expect(out.read.left_out, c.name).toBe(g.left_out);
      expect("waits_on_focus" in out.read, c.name).toBe(true);
    }
    expect("waits_on_focus" in narrowRead(wholeBoard(g), new Set()).read).toBe(
      false,
    );
  });
});

describe("leftOutWords", () => {
  it("names each part the read left out, in words", () => {
    const cases: {
      name: string;
      left: Partial<typeof NONE_LEFT>;
      /** The read is the whole board's, else a card read. */
      whole?: boolean;
      words: string[];
    }[] = [
      { name: "nothing left out", left: {}, words: [] },
      {
        name: "nothing left out of the whole board",
        left: {},
        whole: true,
        words: [],
      },
      {
        name: "one card",
        left: { cards: 1 },
        words: ["1 more card past the limit."],
      },
      {
        name: "one card or entry not shown",
        left: { not_shown: 1 },
        words: ["1 card or entry near this card you are not shown."],
      },
      {
        name: "every part",
        left: {
          cards: 3,
          not_shown: 2,
          ties_unread: true,
          links_elsewhere: 1,
          waits_elsewhere: 4,
          waits_out_of_sight: 1,
          duties_unreadable: 2,
        },
        words: [
          "3 more cards past the limit.",
          "2 cards or entries near this card you are not shown.",
          "More ties exist than were read.",
          "1 link to something that is not a card.",
          "4 waits on a card outside this graph.",
          "1 wait you may not be told of.",
          "2 duties could not be read.",
        ],
      },
      {
        name: "one archived card and one tie of the whole board",
        left: { archived: 1, ties: 1 },
        whole: true,
        words: [
          "1 archived card not shown.",
          "1 tie to a card not shown is not drawn.",
        ],
      },
      {
        name: "every part of the whole board",
        left: {
          archived: 4,
          cards: 3,
          not_shown: 2,
          ties: 5,
          ties_unread: true,
          links_elsewhere: 1,
          waits_elsewhere: 4,
          waits_out_of_sight: 1,
          duties_unreadable: 2,
        },
        whole: true,
        words: [
          "4 archived cards not shown.",
          "3 more cards past the limit.",
          "2 cards or entries you are not shown.",
          "5 ties to cards not shown are not drawn.",
          "More ties exist than were read.",
          "1 link to something that is not a card.",
          "4 waits on a card outside this graph.",
          "1 wait you may not be told of.",
          "2 duties could not be read.",
        ],
      },
    ];
    const notRead =
      "Cards that wait on this card show only when another tie brings them in.";
    for (const c of cases) {
      const g = read([card("a")], []);
      const left = { ...g, left_out: { ...NONE_LEFT, ...c.left } };
      expect(
        leftOutWords(c.whole === true ? wholeBoard(left) : left),
        c.name,
      ).toEqual(c.whole === true ? c.words : [...c.words, notRead]);
    }
  });
});

describe("shownWords", () => {
  it("counts boxes and ties in words, singular for one, and names what was not drawn", () => {
    const cases: {
      name: string;
      graph: FlowRead;
      words: string[];
    }[] = [
      {
        name: "one card with no ties",
        graph: read([card("a")], []),
        words: ["1 card · 0 ties", "This card has no ties."],
      },
      {
        name: "a whole board with no ties",
        graph: wholeBoard(read([card("a"), card("b")], [])),
        words: ["2 cards · 0 ties", "No card has a tie."],
      },
      {
        name: "two cards and one tie",
        graph: read(
          [card("a"), card("b")],
          [{ from: "a", to: "b", kind: "link" }],
        ),
        words: ["2 cards · 1 tie"],
      },
      {
        name: "one tie not drawn",
        graph: read(
          [card("a"), card("b")],
          [
            { from: "a", to: "b", kind: "link" },
            { from: "a", to: "gone", kind: "link" },
          ],
        ),
        words: [
          "2 cards · 1 tie",
          "1 tie not drawn: an end is not a card here.",
        ],
      },
      {
        name: "two ties not drawn",
        graph: read(
          [card("a"), card("b"), card("c")],
          [
            { from: "a", to: "b", kind: "link" },
            { from: "b", to: "c", kind: "parent" },
            { from: "a", to: "gone", kind: "link" },
            { from: "gone", to: "c", kind: "wait" },
          ],
        ),
        words: [
          "3 cards · 2 ties",
          "2 ties not drawn: an end is not a card here.",
        ],
      },
    ];
    for (const c of cases) {
      expect(shownWords(fromBoard(c.graph)), c.name).toEqual(c.words);
    }
  });
});
