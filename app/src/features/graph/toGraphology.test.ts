import type { GraphNode, GraphView, GraphViewEdge } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import {
  BUILD_CHUNK_SIZE,
  buildGraphChunked,
  toGraphology,
} from "./toGraphology";

/** Minimal slim `GraphNode` fixture (FE2A flat wire) — the fields `toGraphology` reads. */
function node(
  id: string,
  opts: { hasChildren?: boolean; enriched?: boolean; kind?: string } = {},
): GraphNode {
  return {
    id,
    name: id,
    kind: opts.kind ?? "code.function_item",
    has_children: opts.hasChildren ?? false,
    enriched: opts.enriched ?? false,
  };
}

function edge(
  from: string,
  to: string,
  family: GraphViewEdge["edge_family"] = "contains",
): GraphViewEdge {
  return {
    from,
    to,
    edge_family: family,
    relation_kind: family === "depends_on" ? "calls" : null,
  };
}

function view(nodes: GraphNode[], edges: GraphViewEdge[]): GraphView {
  return {
    nodes,
    edges,
    node_total: nodes.length,
    edge_total: edges.length,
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
}

describe("toGraphology fold + render attrs", () => {
  it("maps has_children → hasChildren fold-affordance attr", () => {
    const g = toGraphology(
      view(
        [node("parent", { hasChildren: true }), node("child")],
        [edge("parent", "child")],
      ),
    );
    expect(g.getNodeAttribute("parent", "hasChildren")).toBe(true);
    expect(g.getNodeAttribute("child", "hasChildren")).toBe(false);
  });

  it("maps enrichment presence → enriched attr and name → label", () => {
    const g = toGraphology(
      view([node("a", { enriched: true }), node("b")], []),
    );
    expect(g.getNodeAttribute("a", "enriched")).toBe(true);
    expect(g.getNodeAttribute("b", "enriched")).toBe(false);
    expect(g.getNodeAttribute("a", "label")).toBe("a");
  });

  it("carries edge family + relation_kind onto edge attrs", () => {
    const g = toGraphology(
      view([node("a"), node("b")], [edge("a", "b", "depends_on")]),
    );
    const key = g.edges()[0];
    expect(g.getEdgeAttribute(key, "edgeFamily")).toBe("depends_on");
    expect(g.getEdgeAttribute(key, "relationKind")).toBe("calls");
  });

  it("keeps parallel edges of different families (multigraph)", () => {
    const g = toGraphology(
      view(
        [node("a"), node("b")],
        [edge("a", "b", "contains"), edge("a", "b", "depends_on")],
      ),
    );
    expect(g.size).toBe(2);
  });

  it("drops + counts edges whose endpoint was kind-filtered out (never silent)", () => {
    // `ghost` is not in nodes (excluded by the decl-level kind filter upstream).
    const g = toGraphology(view([node("a")], [edge("a", "ghost")]));
    expect(g.size).toBe(0);
    expect(g.getAttribute("droppedEdges")).toBe(1);
  });

  it("self-consistency: order === node_total for the built graph", () => {
    const nodes = [node("a"), node("b"), node("c")];
    const g = toGraphology(view(nodes, []));
    expect(g.order).toBe(nodes.length);
  });
});

/**
 * {@link buildGraphChunked} is the corpus-scale build the FE2e off-thread path
 * hands to sigma; these lock its two invariants the sync builder cannot be relied
 * on to prove: (1) chunked output is BYTE-for-BYTE the same model as the sync
 * builder — same order/size/droppedEdges/attrs — so yielding never changes WHAT is
 * built, only WHEN; (2) an abort rejects with the signal's `reason` and hands back
 * NO partial graph, so a superseded/torn-down build never reaches the renderer.
 * A view LARGER than {@link BUILD_CHUNK_SIZE} is used so ≥2 chunks + a real
 * {@link yieldToMain} macrotask are exercised (a single-chunk view would skip the
 * yield the whole class of bug lives in).
 */
describe("buildGraphChunked (off-thread corpus build)", () => {
  /** A multi-chunk view: > BUILD_CHUNK_SIZE nodes so the node loop yields ≥ once,
   * a chain of contains edges (also > one chunk) so the edge loop yields, and one
   * dangling edge so droppedEdges is non-zero on BOTH paths. */
  function bigView(): GraphView {
    const count = BUILD_CHUNK_SIZE + 100;
    const nodes: GraphNode[] = [];
    const edges: GraphViewEdge[] = [];
    for (let i = 0; i < count; i += 1) {
      nodes.push(
        node(`n${i}`, { hasChildren: i % 2 === 0, enriched: i % 3 === 0 }),
      );
      if (i > 0) edges.push(edge(`n${i - 1}`, `n${i}`));
    }
    // Dangling endpoint (kind-filtered out upstream) → a counted drop, both paths.
    edges.push(edge(`n0`, "ghost"));
    return view(nodes, edges);
  }

  it("builds the SAME model as the sync builder (order/size/droppedEdges parity)", async () => {
    const v = bigView();
    const sync = toGraphology(v);
    const chunked = await buildGraphChunked(v);
    expect(chunked.order).toBe(sync.order);
    expect(chunked.size).toBe(sync.size);
    expect(chunked.getAttribute("droppedEdges")).toBe(
      sync.getAttribute("droppedEdges"),
    );
    expect(chunked.getAttribute("droppedEdges")).toBe(1);
    // Every node's attrs survive the chunk boundaries identically.
    for (const n of chunked.nodes()) {
      expect(chunked.getNodeAttribute(n, "hasChildren")).toBe(
        sync.getNodeAttribute(n, "hasChildren"),
      );
      expect(chunked.getNodeAttribute(n, "enriched")).toBe(
        sync.getNodeAttribute(n, "enriched"),
      );
    }
  });

  it("adds EVERY node (no silent cap) across the yield boundary", async () => {
    const v = bigView();
    const g = await buildGraphChunked(v);
    expect(g.order).toBe(v.nodes.length);
  });

  it("rejects with the signal reason when aborted before start (no partial graph)", async () => {
    const ac = new AbortController();
    const reason = new Error("superseded by newer view");
    ac.abort(reason);
    await expect(buildGraphChunked(bigView(), ac.signal)).rejects.toBe(reason);
  });

  it("rejects mid-build when the signal aborts during a yield", async () => {
    const ac = new AbortController();
    const p = buildGraphChunked(bigView(), ac.signal);
    // Abort on the next macrotask — lands inside a yieldToMain gap between chunks.
    setTimeout(() => ac.abort(new Error("torn down")), 0);
    await expect(p).rejects.toThrow("torn down");
  });
});
