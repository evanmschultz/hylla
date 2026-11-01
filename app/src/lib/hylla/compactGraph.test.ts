import { describe, expect, it } from "vitest";
import { decodeCompactGraph } from "./compactGraph";

const wire = () => ({
  ids: ["a@main/f", "a@main/g", "a@main/filtered", "elsewhere@main/missing"],
  relations: [
    ["contains", null],
    ["depends_on", "calls"],
    ["depends_on", "imports"],
  ],
  nodes: [
    [0, "f", "code.Function", true, false],
    [1, "g", "code.Function", false, true],
  ],
  edges: [
    [0, 1, 0],
    [0, 1, 1],
    [0, 1, 2],
    [1, 1, 1],
    [0, 2, 1],
    [3, 0, 2],
  ],
  node_total: 2,
  edge_total: 6,
  truncated: false,
  excluded: {
    nodes: 1,
    nodes_by_kind: { "code.ImportTarget": 1 },
    edges_dangling_filtered: 1,
    edges_dangling_unresolved: 1,
  },
  concept_groups: [
    {
      concept_id: "concept@main/sense",
      slug: "sense",
      summary: "grounded",
      members: ["a@main/g", "elsewhere@main/member"],
    },
  ],
});

describe("compact graph boundary", () => {
  it("keeps parallel relations, self loops, absent endpoints and concept identities", () => {
    const raw = wire();
    expect(decodeCompactGraph(raw)).toEqual({
      nodes: [
        {
          id: "a@main/f",
          name: "f",
          kind: "code.Function",
          has_children: true,
          enriched: false,
        },
        {
          id: "a@main/g",
          name: "g",
          kind: "code.Function",
          has_children: false,
          enriched: true,
        },
      ],
      edges: [
        {
          from: "a@main/f",
          to: "a@main/g",
          edge_family: "contains",
          relation_kind: null,
        },
        {
          from: "a@main/f",
          to: "a@main/g",
          edge_family: "depends_on",
          relation_kind: "calls",
        },
        {
          from: "a@main/f",
          to: "a@main/g",
          edge_family: "depends_on",
          relation_kind: "imports",
        },
        {
          from: "a@main/g",
          to: "a@main/g",
          edge_family: "depends_on",
          relation_kind: "calls",
        },
        {
          from: "a@main/f",
          to: "a@main/filtered",
          edge_family: "depends_on",
          relation_kind: "calls",
        },
        {
          from: "elsewhere@main/missing",
          to: "a@main/f",
          edge_family: "depends_on",
          relation_kind: "imports",
        },
      ],
      node_total: 2,
      edge_total: 6,
      truncated: false,
      excluded: raw.excluded,
      concept_groups: raw.concept_groups,
    });
  });

  it("accepts an empty selected graph", () => {
    expect(
      decodeCompactGraph({
        ...wire(),
        ids: [],
        relations: [],
        nodes: [],
        edges: [],
        node_total: 0,
        edge_total: 0,
      }).nodes,
    ).toEqual([]);
  });

  it.each([
    [
      "negative endpoint",
      (w: ReturnType<typeof wire>) => {
        w.edges[0][0] = -1;
      },
    ],
    [
      "fractional endpoint",
      (w: ReturnType<typeof wire>) => {
        w.edges[0][1] = 0.5;
      },
    ],
    [
      "absent endpoint",
      (w: ReturnType<typeof wire>) => {
        w.edges[0][0] = 4;
      },
    ],
    [
      "absent relation",
      (w: ReturnType<typeof wire>) => {
        w.edges[0][2] = 3;
      },
    ],
    [
      "short edge",
      (w: ReturnType<typeof wire>) => {
        w.edges[0].pop();
      },
    ],
    [
      "long edge",
      (w: ReturnType<typeof wire>) => {
        w.edges[0].push(0);
      },
    ],
    [
      "short node",
      (w: ReturnType<typeof wire>) => {
        w.nodes[0].pop();
      },
    ],
    [
      "wrong flag",
      (w: ReturnType<typeof wire>) => {
        w.nodes[0][3] = "true";
      },
    ],
    [
      "wrong name",
      (w: ReturnType<typeof wire>) => {
        w.nodes[0][1] = false;
      },
    ],
    [
      "unknown family",
      (w: ReturnType<typeof wire>) => {
        w.relations[0][0] = "made_up";
      },
    ],
    [
      "invalid relation",
      (w: ReturnType<typeof wire>) => {
        w.relations[0][1] = "calls";
      },
    ],
    [
      "missing verb",
      (w: ReturnType<typeof wire>) => {
        w.relations[1][1] = null;
      },
    ],
    [
      "duplicate id",
      (w: ReturnType<typeof wire>) => {
        w.ids[1] = w.ids[0];
      },
    ],
    [
      "wrong count",
      (w: ReturnType<typeof wire>) => {
        w.edge_total = 7;
      },
    ],
    [
      "wrong exclusion",
      (w: ReturnType<typeof wire>) => {
        w.excluded.nodes = -1;
      },
    ],
  ] as const)("rejects %s", (_name, mutate) => {
    const raw = wire();
    mutate(raw);
    expect(() => decodeCompactGraph(raw)).toThrow();
  });

  it.each([
    null,
    [],
    {},
    { ...wire(), ids: [false] },
    { ...wire(), nodes: null },
    { ...wire(), excluded: null },
    { ...wire(), truncated: "false" },
    {
      ...wire(),
      concept_groups: [
        { concept_id: false, slug: "x", summary: "x", members: [] },
      ],
    },
    {
      ...wire(),
      concept_groups: [
        { concept_id: "x", slug: "x", summary: "x", members: [1] },
      ],
    },
  ])("rejects malformed envelopes and types", (raw) => {
    expect(() => decodeCompactGraph(raw)).toThrow();
  });
});
