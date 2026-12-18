import type { GraphView } from "@/lib/hylla";
import type { CompactView } from "@/lib/hylla/compactGraph";
import { expect, it } from "vitest";
import { hoverLinks, toCosmos } from "./toCosmos";
import { buildGraphChunked, toGraphology } from "./toGraphology";

const ids = ["root", "child", "caller", "other"];
const json: GraphView = {
  nodes: ids.map((id, i) => ({
    id,
    name: i === 1 ? "Child" : "",
    kind: i === 0 ? "file" : "function",
    enriched: i === 1,
    has_children: i === 0,
  })),
  edges: [
    {
      from: "caller",
      to: "child",
      edge_family: "depends_on",
      relation_kind: "calls",
    },
    { from: "root", to: "child", edge_family: "contains", relation_kind: null },
    {
      from: "other",
      to: "other",
      edge_family: "depends_on",
      relation_kind: "calls",
    },
  ],
  node_total: 4,
  edge_total: 3,
  truncated: false,
  excluded: {
    nodes: 0,
    nodes_by_kind: {},
    edges_dangling_filtered: 0,
    edges_dangling_unresolved: 0,
    edges_left_out: 0,
  },
  concept_groups: [],
};

it("keeps point kinds in point order, not legend rank", () => {
  const input = toCosmos(toGraphology(json));
  expect(Array.from(input.pointKinds, (k) => input.kindNames[k])).toEqual([
    "file",
    "function",
    "function",
    "function",
  ]);
});

function sample() {
  const { nodes, edges, ...meta } = json;
  const reads: number[] = [];
  const columns: CompactView = {
    ...meta,
    compact: true,
    preparationMs: 1,
    positions: Float32Array.of(10, 20, 30, 40, 50, 60, 70, 80),
    links: Uint32Array.of(2, 1, 0, 1, 3, 3),
    pointKinds: Uint32Array.of(1, 0, 0, 0),
    kindNames: ["function", "file"],
    flags: Uint8Array.of(2, 1, 0, 0),
    edgeKinds: Uint32Array.of(0, 1, 0),
    edgeTypes: edges.slice(0, 2).map((edge) => ({
      edgeFamily: edge.edge_family,
      relationKind: edge.relation_kind,
    })),
    idAt(i) {
      reads.push(i);
      return ids[i];
    },
    nameAt(i) {
      reads.push(i);
      return nodes[i].name;
    },
    indexOf(id) {
      const index = ids.indexOf(id);
      return index < 0 ? undefined : index;
    },
  };
  return { columns, reads };
}

it("projects compact positions and kinds without reading point text", async () => {
  const { columns, reads } = sample();
  const input = toCosmos(await buildGraphChunked(columns));
  expect(reads).toEqual([]);
  expect(input.pointPositions).toEqual(columns.positions);
  expect(input.pointKinds).toEqual(columns.pointKinds);
  expect(input.kindNames).toEqual(columns.kindNames);
  expect(input.idToIndex.get("root")).toBe(0);
  expect(input.idToIndex.has("missing")).toBe(false);
  expect(reads).toEqual([]);
  expect(input.pointLabels[1]).toBe("Child");
  expect(new Set(reads)).toEqual(new Set([1]));
  expect([...input.pointLabels]).toEqual(["root", "Child", "caller", "other"]);
  expect([...input.indexToId]).toEqual(ids);
  const entries = ids.map((id, i) => [id, i]);
  expect([...input.idToIndex]).toEqual(entries);
  const visited: [string, number][] = [];
  input.idToIndex.forEach((i, id) => {
    visited.push([id, i]);
  });
  expect(visited).toEqual(entries);
});

it("matches JSON links, styling and hover through folds and pins", async () => {
  const graph = await buildGraphChunked(sample().columns);
  const reference = toGraphology(json);
  for (const [fold, selection, pin] of [
    [[], null, false],
    [["child", "absent"], null, false],
    [["child"], "child", true],
    [[], "caller", false],
    [["child"], "caller", true],
  ] as const) {
    const hidden = new Set<string>(fold);
    const actual = toCosmos(graph, hidden, selection, undefined, pin);
    const expected = toCosmos(reference, hidden, selection, undefined, pin);
    for (const key of [
      "pointColors",
      "pointDegrees",
      "pointSizes",
      "legend",
      "visibleCount",
      "hiddenCount",
      "pinnedOutCount",
      "links",
      "linkColors",
      "linkWidths",
      "linkFoldedEnds",
      "lit",
      "pinned",
    ] as const) {
      expect(actual[key], `${fold}/${selection}/${pin}: ${key}`).toEqual(
        expected[key],
      );
    }
    expect(hoverLinks(graph, actual, "other")).toEqual(
      hoverLinks(reference, expected, "other"),
    );
  }
});
