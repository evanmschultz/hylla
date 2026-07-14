import { beforeEach, describe, expect, it } from "vitest";

import type { GraphNode, GraphView, Scope } from "@/lib/hylla";
import { useGraphStore } from "./store";

/**
 * Store stale-selection reconcile (DL-27 hold). `setView` MUST clear a selection
 * whose node vanished from the refetched set (out-of-process ingest removed /
 * replaced it) so no inspector panel dangles on a non-existent node. Pure
 * `getState()` assertions — zustand needs no DOM.
 */

const SCOPE: Scope = { Artifact: { artifact_id: "a", branch: "main" } };

function node(id: string): GraphNode {
  return {
    core: { id, scope: SCOPE, kind: "code.function_item", name: id, locator: null, content: null },
    version: { version_start: 1_000_000, version_end: null },
    enrichment: null,
    has_children: false,
  };
}

function view(nodes: GraphNode[]): GraphView {
  return { nodes, edges: [], node_total: nodes.length, edge_total: 0, truncated: false, communities: [] };
}

describe("useGraphStore setView selection-reconcile", () => {
  beforeEach(() => {
    useGraphStore.setState({ selection: null, view: null, status: "idle", error: null });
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
