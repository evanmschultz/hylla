import type { CompactView } from "@/lib/hylla/compactGraph";
import { expect, it } from "vitest";
import {
  chainIndexOf,
  dependencyLevels,
  oneEdgeAway,
  walkChain,
} from "./chain";
import { useGraphStore } from "./store";
import { buildGraphChunked } from "./toGraphology";
import { collectDescendants, foldsAbove } from "./useFold";

function sample() {
  const ids = ["root", "child", "value"];
  const reads: string[] = [];
  const view: CompactView = {
    compact: true,
    preparationMs: 1,
    node_total: 3,
    edge_total: 7,
    truncated: false,
    excluded: {
      nodes: 0,
      nodes_by_kind: {},
      edges_dangling_filtered: 1,
      edges_dangling_unresolved: 2,
      edges_left_out: 0,
    },
    concept_groups: [],
    positions: new Float32Array(6),
    links: new Uint32Array([0, 1, 0, 1, 2, 1, 1, 1]),
    pointKinds: new Uint32Array(3),
    kindNames: ["code.function_item"],
    flags: new Uint8Array([2, 1, 0]),
    edgeKinds: new Uint32Array([0, 1, 2, 1]),
    edgeTypes: [
      { edgeFamily: "contains", relationKind: null },
      { edgeFamily: "depends_on", relationKind: "calls" },
      { edgeFamily: "defines_value_of", relationKind: null },
    ],
    idAt(i) {
      reads.push(ids[i]);
      return ids[i];
    },
    nameAt(i) {
      reads.push(ids[i]);
      return ids[i].toUpperCase();
    },
    indexOf(id) {
      const at = ids.indexOf(id);
      return at < 0 ? undefined : at;
    },
  };
  return { view, reads };
}

it("reconciles map and flow picks without decoding the graph", () => {
  const { view, reads } = sample();
  const prior = useGraphStore.getState();
  try {
    prior.select("root");
    prior.setView(view);
    expect(useGraphStore.getState().selection).toBe("root");
    prior.setFlowShown(true);
    prior.select("absent");
    prior.setView(view);
    expect(useGraphStore.getState().selection).toBe("absent");
    prior.setFlowShown(false);
    expect(useGraphStore.getState().selection).toBeNull();
    expect(reads).toEqual([]);
  } finally {
    useGraphStore.setState(prior);
  }
});

it("builds and walks a compact chain without reading names or ids", async () => {
  const { view, reads } = sample();
  const graph = await buildGraphChunked(view);
  expect(graph.order).toBe(3);
  expect(graph.size).toBe(4);
  expect(graph.getAttribute("droppedEdges")).toBe(3);
  expect(graph.getNodeAttribute("root", "hasChildren")).toBe(true);
  const index = chainIndexOf(graph);
  expect(index.at.get("root")).toBe(0);
  expect([...walkChain(index, 0).down]).toEqual([0, 1, 1]);
  expect([...dependencyLevels(index)]).toEqual([2, 1, 0]);
  expect(reads).toEqual([]);
  expect(graph.getNodeAttributes("child")).toEqual({
    label: "CHILD",
    kind: "code.function_item",
    enriched: true,
    hasChildren: false,
  });
});

it("lists each neighbour once for parallel edges and loops in either direction", async () => {
  const { view, reads } = sample();
  const graph = await buildGraphChunked(view);
  expect(graph.neighbors("root")).toEqual(["child"]);
  expect(reads).toEqual(["child"]);
  expect(graph.neighbors("child").sort()).toEqual(["child", "root", "value"]);
});

it("keeps parallel families, reverses value edges and folds only containment", async () => {
  const graph = await buildGraphChunked(sample().view);
  expect(graph.degree("child")).toBe(5);
  expect(oneEdgeAway(graph, "child", "up")).toEqual([
    { id: "root", families: ["contains", "depends_on"] },
  ]);
  expect(oneEdgeAway(graph, "child", "down")).toEqual([
    { id: "value", families: ["defines_value_of"] },
  ]);
  const roots = new Set(["root"]);
  expect(collectDescendants(graph, roots)).toEqual(new Set(["child"]));
  expect(foldsAbove(graph, roots, "child")).toEqual(roots);
  expect(foldsAbove(graph, roots, "value")).toEqual(new Set());
});
