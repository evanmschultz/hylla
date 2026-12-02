import type { CodeFlow, CodeFlowEdge, CodeFlowNode } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import { FLOW_TONES } from "./flowColors";
import { shownWords } from "./fromBoard";
import {
  CODE_BOX_HEIGHT,
  CODE_BOX_WIDTH,
  CODE_NOUNS,
  codeFlowLeftOut,
  fromCodeFlow,
} from "./fromCodeFlow";
import { EdgeKind, EdgeRoute, levelLayout } from "./layout/levelLayout";

/** A node of the core's answer, as T4's flow view sends it. */
function node(
  id: string,
  column: number,
  over: Partial<CodeFlowNode> = {},
): CodeFlowNode {
  return {
    id,
    kind: "code.function_item",
    name: `fn_${id}`,
    column,
    via: column === 0 ? null : "f",
    more_up: false,
    more_down: false,
    ...over,
  };
}

const calls = (from: string, to: string): CodeFlowEdge => ({
  from,
  to,
  family: "depends_on",
  verb: "calls",
});

const COMPLETE = { depth_limited: false, nodes_cut: 0, edges_cut: 0 };

function answer(nodes: CodeFlowNode[], edges: CodeFlowEdge[]): CodeFlow {
  return { nodes, edges, truncation: COMPLETE, missing_focus: false };
}

/** Each box as "id level detail", and each edge as "upper>lower kind". */
function drawn(flow: CodeFlow) {
  const input = fromCodeFlow(flow);
  const ids = input.nodes.map((n) => n.id);
  return {
    boxes: input.nodes.map(
      (n, i) => `${n.id} ${input.graph.level?.[i]} ${n.detail}`,
    ),
    edges: Array.from(
      input.graph.upper,
      (u, k) =>
        `${ids[u]}>${ids[input.graph.lower[k]]} ${input.graph.kind[k] === EdgeKind.level ? "level" : "wait"}`,
    ),
    focus: input.focus,
    dropped: input.dropped,
  };
}

describe("fromCodeFlow", () => {
  it("maps each answer shape to boxes at their columns and level edges from the upper end", () => {
    const cases: {
      name: string;
      flow: CodeFlow;
      boxes: string[];
      edges: string[];
      focus: string | null;
      dropped: number;
    }[] = [
      {
        name: "callers below zero and callees above it, levels from the least column",
        flow: answer(
          [node("f", 0), node("u", -2), node("c", -1), node("d", 1)],
          [calls("u", "c"), calls("c", "f"), calls("f", "d")],
        ),
        boxes: [
          "f 2 function item",
          "u 0 function item",
          "c 1 function item",
          "d 3 function item",
        ],
        edges: ["u>c level", "c>f level", "f>d level"],
        focus: "f",
        dropped: 0,
      },
      {
        name: "every edge kind is a level edge with from as its upper end",
        flow: answer(
          [node("m", -1, { kind: "code.mod_item" }), node("f", 0)],
          [
            { from: "m", to: "f", family: "contains", verb: null },
            { from: "f", to: "m", family: "defines_value_of", verb: null },
          ],
        ),
        boxes: ["m 0 mod item", "f 1 function item"],
        edges: ["m>f level", "f>m level"],
        focus: "f",
        dropped: 0,
      },
      {
        name: "the more flags say more in the detail line, with no count",
        flow: answer(
          [
            node("f", 0),
            node("a", -1, { more_up: true }),
            node("b", 1, { more_down: true }),
            node("c", 1, { more_up: true, more_down: true }),
          ],
          [],
        ),
        boxes: [
          "f 1 function item",
          "a 0 function item · more up",
          "b 2 function item · more down",
          "c 2 function item · more up and down",
        ],
        edges: [],
        focus: "f",
        dropped: 0,
      },
      {
        name: "a cycle keeps both edges, each from its own upper end",
        flow: answer(
          [node("f", 0), node("g", 1)],
          [calls("f", "g"), calls("g", "f")],
        ),
        boxes: ["f 0 function item", "g 1 function item"],
        edges: ["f>g level", "g>f level"],
        focus: "f",
        dropped: 0,
      },
      {
        name: "an empty answer",
        flow: answer([], []),
        boxes: [],
        edges: [],
        focus: null,
        dropped: 0,
      },
      {
        name: "an edge between the same pair is kept once, and an edge to no node is dropped",
        flow: answer(
          [node("f", 0), node("g", 1)],
          [
            calls("f", "g"),
            { from: "f", to: "g", family: "depends_on", verb: "references" },
            calls("f", "g"),
            calls("f", "gone"),
          ],
        ),
        boxes: ["f 0 function item", "g 1 function item"],
        edges: ["f>g level"],
        focus: "f",
        dropped: 3,
      },
      {
        name: "a node sent twice is one box",
        flow: answer([node("f", 0), node("f", 0)], []),
        boxes: ["f 0 function item"],
        edges: [],
        focus: "f",
        dropped: 0,
      },
    ];
    for (const c of cases) {
      const got = drawn(c.flow);
      expect(got.boxes, c.name).toEqual(c.boxes);
      expect(got.edges, c.name).toEqual(c.edges);
      expect(got.focus, c.name).toBe(c.focus);
      expect(got.dropped, c.name).toBe(c.dropped);
    }
  });

  it("draws each box 220 by 56, titled by its name, with a mark and a theme tone by its kind", () => {
    const kinds = [
      "code.function_item",
      "code.method_declaration",
      "code.struct_item",
      "code.class_definition",
      "code.mod_item",
      "code.const_item",
      "code.macro_definition",
    ];
    const input = fromCodeFlow(
      answer(
        kinds.map((kind, i) => node(`n${i}`, i, { kind })),
        [],
      ),
    );
    expect([...input.width]).toEqual(kinds.map(() => CODE_BOX_WIDTH));
    expect([...input.height]).toEqual(kinds.map(() => CODE_BOX_HEIGHT));
    expect([CODE_BOX_WIDTH, CODE_BOX_HEIGHT]).toEqual([220, 56]);
    expect(input.nodes.map((n) => `${n.title} ${n.mark} ${n.tone}`)).toEqual([
      "fn_n0 fn blue",
      "fn_n1 fn blue",
      "fn_n2 type magenta",
      "fn_n3 type magenta",
      "fn_n4 mod green",
      "fn_n5 val yellow",
      "fn_n6 mac cyan",
    ]);
    for (const n of input.nodes) expect(FLOW_TONES).toContain(n.tone);
    expect(input.whole).toBe(false);
  });

  it("says in the code flow's own nouns what it draws", () => {
    const input = fromCodeFlow(
      answer([node("f", 0), node("g", 1)], [calls("f", "g")]),
    );
    expect(shownWords(input, CODE_NOUNS)).toEqual(["2 nodes · 1 edge"]);
    expect(
      shownWords(fromCodeFlow(answer([node("f", 0)], [])), CODE_NOUNS),
    ).toEqual(["1 node · 0 edges", "This node has no edges."]);
  });

  it("lays a code cycle out in the column order, the back edge drawn against the flow", () => {
    // u calls f, f calls g, g calls u: the core put them at -1, 0 and 1.
    const input = fromCodeFlow(
      answer(
        [node("f", 0), node("u", -1), node("g", 1)],
        [calls("u", "f"), calls("f", "g"), calls("g", "u")],
      ),
    );
    const laid = levelLayout(input.graph);
    expect([...laid.level]).toEqual([1, 0, 2]);
    expect([...laid.route]).toEqual([
      EdgeRoute.routed,
      EdgeRoute.routed,
      EdgeRoute.reversed,
    ]);
    // Given levels leave nothing for the cycle walk to cut.
    expect([...laid.brokenEdges]).toEqual([]);
  });
});

describe("codeFlowLeftOut", () => {
  it("says what the core cut, one sentence a part", () => {
    const cases: { name: string; flow: CodeFlow; words: string[] }[] = [
      { name: "a complete answer", flow: answer([], []), words: [] },
      {
        name: "a missing focus",
        flow: { ...answer([], []), missing_focus: true },
        words: ["The focus node is not in the graph at this time."],
      },
      {
        name: "the hop limit",
        flow: {
          ...answer([], []),
          truncation: { ...COMPLETE, depth_limited: true },
        },
        words: ["More nodes lie past the hops shown."],
      },
      {
        name: "one node and one edge cut",
        flow: {
          ...answer([], []),
          truncation: { depth_limited: false, nodes_cut: 1, edges_cut: 1 },
        },
        words: [
          "At least 1 more node past the node limit.",
          "At least 1 more edge to those nodes is not drawn.",
        ],
      },
      {
        name: "several cut",
        flow: {
          ...answer([], []),
          truncation: { depth_limited: true, nodes_cut: 4, edges_cut: 7 },
        },
        words: [
          "More nodes lie past the hops shown.",
          "At least 4 more nodes past the node limit.",
          "At least 7 more edges to those nodes are not drawn.",
        ],
      },
    ];
    for (const c of cases) {
      expect(codeFlowLeftOut(c.flow), c.name).toEqual(c.words);
    }
  });
});
