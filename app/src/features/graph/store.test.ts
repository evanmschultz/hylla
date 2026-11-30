import type { GraphNode, GraphView } from "@/lib/hylla";
import { beforeEach, describe, expect, it } from "vitest";
import { useGraphStore } from "./store";

/**
 * Store stale-selection reconcile. `setView` MUST clear a selection
 * whose node vanished from the refetched set (out-of-process ingest removed /
 * replaced it) so no inspector panel dangles on a non-existent node. Pure
 * `getState()` assertions — zustand needs no DOM.
 */

/** Minimal slim `GraphNode` fixture (FE2A flat wire). */
function node(id: string): GraphNode {
  return {
    id,
    name: id,
    kind: "code.function_item",
    has_children: false,
    enriched: false,
  };
}

function view(nodes: GraphNode[]): GraphView {
  return {
    nodes,
    edges: [],
    node_total: nodes.length,
    edge_total: 0,
    truncated: false,
    excluded: {
      nodes: 0,
      nodes_by_kind: {},
      edges_dangling_filtered: 0,
      edges_dangling_unresolved: 0,
    },
    concept_groups: [],
  };
}

describe("useGraphStore setView selection-reconcile", () => {
  beforeEach(() => {
    useGraphStore.setState({
      selection: null,
      pinned: false,
      list: null,
      isDrawn: () => false,
      view: null,
      status: "idle",
      error: null,
    });
  });

  it("keeps a selection still present in the refetched view", () => {
    const s = useGraphStore.getState();
    s.setView(view([node("x"), node("y")]));
    s.select("x");
    s.setView(view([node("x"), node("z")])); // y replaced by z; x survives
    expect(useGraphStore.getState().selection).toBe("x");
    expect(useGraphStore.getState().status).toBe("ready");
  });

  it("clears a selection absent from the refetched view (never dangling)", () => {
    const s = useGraphStore.getState();
    s.setView(view([node("x"), node("y")]));
    s.select("y");
    s.setView(view([node("x"), node("z")])); // y gone → selection must clear
    expect(useGraphStore.getState().selection).toBeNull();
  });

  it("clears the selection when the refetched view is empty", () => {
    const s = useGraphStore.getState();
    s.setView(view([node("x")]));
    s.select("x");
    s.setView(view([])); // empty ⇒ selection cleared + empty phase
    expect(useGraphStore.getState().selection).toBeNull();
    expect(useGraphStore.getState().status).toBe("empty");
  });

  it("leaves a null selection null (no spurious write)", () => {
    const s = useGraphStore.getState();
    s.setView(view([node("x")]));
    expect(useGraphStore.getState().selection).toBeNull();
  });
});

describe("useGraphStore pin", () => {
  beforeEach(() => {
    useGraphStore.setState({
      selection: null,
      pinned: false,
      list: null,
      isDrawn: () => false,
      view: null,
      status: "idle",
      error: null,
    });
  });

  it("keeps a pin on a node still present in the refetched view", () => {
    const s = useGraphStore.getState();
    s.setView(view([node("x"), node("y")]));
    s.setStage({ selection: "x", pinned: true, list: null });
    s.setView(view([node("x"), node("z")]));
    expect(useGraphStore.getState().pinned).toBe(true);
  });

  it("drops the pin with a selection absent from the refetched view", () => {
    const s = useGraphStore.getState();
    s.setView(view([node("x"), node("y")]));
    s.setStage({ selection: "y", pinned: true, list: null });
    s.setView(view([node("x")]));
    expect(useGraphStore.getState().selection).toBeNull();
    expect(useGraphStore.getState().pinned).toBe(false);
  });

  it("an outside pick on the pinned chain takes the pin", () => {
    const s = useGraphStore.getState();
    s.setDrawnTest((id) => id === "x" || id === "y");
    s.setStage({ selection: "x", pinned: true, list: null });
    s.select("y");
    expect(useGraphStore.getState().selection).toBe("y");
    expect(useGraphStore.getState().pinned).toBe(true);
  });

  it("an outside pick off the pinned chain drops the pin and selects", () => {
    const s = useGraphStore.getState();
    s.setDrawnTest((id) => id === "x");
    s.setStage({ selection: "x", pinned: true, list: null });
    s.select("z");
    expect(useGraphStore.getState().selection).toBe("z");
    expect(useGraphStore.getState().pinned).toBe(false);
  });

  it("a null pick clears the selection and the pin", () => {
    const s = useGraphStore.getState();
    s.setStage({ selection: "x", pinned: true, list: null });
    s.select(null);
    expect(useGraphStore.getState().selection).toBeNull();
    expect(useGraphStore.getState().pinned).toBe(false);
  });
});
