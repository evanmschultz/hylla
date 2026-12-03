import type { GraphNode, GraphView } from "@/lib/hylla";
import { beforeEach, describe, expect, it } from "vitest";
import { useGraphStore } from "./store";

/**
 * Store stale-selection reconcile. `setView` MUST clear a selection
 * whose node vanished from the refetched set (out-of-process ingest removed /
 * replaced it) so no inspector panel dangles on a non-existent node. Pure
 * `getState()` assertions — zustand needs no DOM.
 */

/** Minimal slim `GraphNode` fixture. */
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
      edges_left_out: 0,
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

describe("useGraphStore read, pick and retry", () => {
  beforeEach(() => {
    useGraphStore.setState(useGraphStore.getInitialState(), true);
  });

  it("records the running read without leaving the phase it is in", () => {
    useGraphStore.getState().setView(view([node("x")]));
    useGraphStore.getState().setRead({ since: 1_000, stalled: true });
    expect(useGraphStore.getState()).toMatchObject({
      status: "ready",
      error: null,
      read: { since: 1_000, stalled: true },
    });
  });

  it.each([
    ["setView", () => useGraphStore.getState().setView(view([node("x")]))],
    ["setLoading", () => useGraphStore.getState().setLoading()],
    ["setEmpty", () => useGraphStore.getState().setEmpty()],
    ["setError", () => useGraphStore.getState().setError("boom")],
    ["setLinkError", () => useGraphStore.getState().setLinkError("bad link")],
    ["a pick of another scope", () => useGraphStore.getState().pick("Corpus")],
  ])("%s ends it", (_name, leave) => {
    useGraphStore.getState().setRead({ since: 1_000, stalled: true });
    leave();
    expect(useGraphStore.getState().read).toBeNull();
  });

  it("marks a failed read apart from a failed poll", () => {
    useGraphStore.getState().setError("poll down");
    expect(useGraphStore.getState().failedRead).toBe(false);
    useGraphStore.getState().setError("read down", true);
    expect(useGraphStore.getState()).toMatchObject({
      status: "error",
      error: "read down",
      failedRead: true,
    });
  });

  it("a pick takes the scope, drops the old head and counts", () => {
    useGraphStore.getState().setHead({
      node_count: 1,
      edge_count: 0,
      max_snapshot: 1,
    });
    useGraphStore.getState().setError("read down", true);
    useGraphStore.getState().pick("Corpus");
    expect(useGraphStore.getState()).toMatchObject({
      scope: "Corpus",
      head: null,
      status: "loading",
      error: null,
      failedRead: false,
      picks: 1,
    });
  });

  it("keeps the running read through a Retry and a pick of the same scope", () => {
    useGraphStore.getState().setScope("Corpus");
    useGraphStore.getState().setRead({ since: 1_000, stalled: true });
    useGraphStore.getState().retry();
    useGraphStore.getState().pick("Corpus");
    expect(useGraphStore.getState().read).toEqual({
      since: 1_000,
      stalled: true,
    });
  });

  it("says a read is overdue as an error while it still runs and no view is shown", () => {
    useGraphStore.getState().setRead({ since: 1_000, stalled: true });
    useGraphStore.getState().setOverdue("still loading in the background");
    expect(useGraphStore.getState()).toMatchObject({
      status: "error",
      error: "still loading in the background",
      failedRead: false,
      retryable: true,
      read: {
        since: 1_000,
        stalled: true,
        overdue: "still loading in the background",
      },
    });
  });

  it("keeps a shown view through an overdue read, and puts the words on the read", () => {
    useGraphStore.getState().setView(view([node("x")]));
    useGraphStore.getState().setRead({ since: 1_000, stalled: true });
    useGraphStore.getState().setOverdue("still loading in the background");
    expect(useGraphStore.getState()).toMatchObject({
      status: "ready",
      error: null,
      read: {
        since: 1_000,
        stalled: true,
        overdue: "still loading in the background",
      },
    });
  });

  it("keeps a shown view when its refresh is given up, and a Retry keeps it shown", () => {
    useGraphStore.getState().setView(view([node("x")]));
    useGraphStore.getState().setRead({ since: 1_000, stalled: true });
    useGraphStore.getState().setGivenUp("given up; this view may be old");
    expect(useGraphStore.getState()).toMatchObject({
      status: "ready",
      error: null,
      read: null,
      givenUp: "given up; this view may be old",
    });
    useGraphStore.getState().retry();
    expect(useGraphStore.getState()).toMatchObject({
      status: "ready",
      givenUp: null,
      retries: 1,
    });
  });

  it("a give-up with no view shown is a failed read", () => {
    useGraphStore.getState().setRead({ since: 1_000, stalled: true });
    useGraphStore.getState().setGivenUp("given up");
    expect(useGraphStore.getState()).toMatchObject({
      status: "error",
      error: "given up",
      failedRead: true,
      read: null,
      givenUp: null,
    });
  });

  it("hiding an overdue alert keeps the read and counts no Retry", () => {
    useGraphStore.getState().setRead({ since: 1_000, stalled: true });
    useGraphStore.getState().setOverdue("slow");
    useGraphStore.getState().hide();
    expect(useGraphStore.getState()).toMatchObject({
      status: "loading",
      error: null,
      read: { since: 1_000, stalled: true, overdue: "slow" },
      retries: 0,
    });
  });

  it("offers no Retry for a broken scope link, and Retry for every other error", () => {
    useGraphStore.getState().setLinkError("bad link");
    expect(useGraphStore.getState()).toMatchObject({
      status: "error",
      error: "bad link",
      failedRead: false,
      retryable: false,
    });
    useGraphStore.getState().setError("poll down");
    expect(useGraphStore.getState().retryable).toBe(true);
  });

  it("a retry clears the failure and counts", () => {
    useGraphStore.getState().setError("read down", true);
    useGraphStore.getState().retry();
    expect(useGraphStore.getState()).toMatchObject({
      status: "loading",
      error: null,
      failedRead: false,
      retries: 1,
    });
  });
});

describe("useGraphStore while the flow layout is shown", () => {
  beforeEach(() => {
    useGraphStore.setState(useGraphStore.getInitialState(), true);
  });

  it("keeps a selection a new view lacks while the flow is shown, and clears it back on the map", () => {
    const s = useGraphStore.getState();
    s.setView(view([node("x")]));
    s.setFlowShown(true);
    s.select("deep");
    s.setView(view([node("x"), node("z")]));
    expect(useGraphStore.getState().selection).toBe("deep");
    expect(useGraphStore.getState().pinned).toBe(false);
    s.setFlowShown(false);
    expect(useGraphStore.getState().selection).toBeNull();
  });

  it("keeps a selection the map's view holds when the map is shown again", () => {
    const s = useGraphStore.getState();
    s.setView(view([node("x")]));
    s.setFlowShown(true);
    s.select("x");
    s.setFlowShown(false);
    expect(useGraphStore.getState().selection).toBe("x");
  });

  it("clears the selection when another scope is picked while the flow is shown", () => {
    const a = { Artifact: { artifact_id: "a", branch: "main" } } as const;
    const b = { Artifact: { artifact_id: "b", branch: "main" } } as const;
    const s = useGraphStore.getState();
    s.setScope(a);
    s.setFlowShown(true);
    s.select("deep");
    s.pick(a);
    expect(useGraphStore.getState().selection).toBe("deep");
    s.pick(b);
    expect(useGraphStore.getState().selection).toBeNull();
  });

  it("drops the map's open list of next steps when the flow is shown", () => {
    useGraphStore.setState({
      selection: "x",
      list: { dir: "down", items: [], active: 0 } as never,
    });
    useGraphStore.getState().setFlowShown(true);
    expect(useGraphStore.getState().list).toBeNull();
    expect(useGraphStore.getState().selection).toBe("x");
  });
});

describe("useGraphStore node picks from outside the canvas", () => {
  beforeEach(() => {
    useGraphStore.setState(useGraphStore.getInitialState(), true);
  });

  it("counts each outside pick as its own event, the same node picked twice too", () => {
    const s = useGraphStore.getState();
    expect(useGraphStore.getState().nodePick).toBeNull();
    s.select("x");
    const first = useGraphStore.getState().nodePick;
    expect(first).toEqual({ id: "x", seq: 1 });
    s.select("x");
    const second = useGraphStore.getState().nodePick;
    expect(second).toEqual({ id: "x", seq: 2 });
    expect(second).not.toBe(first);
    expect(useGraphStore.getState().selection).toBe("x");
    s.select(null);
    expect(useGraphStore.getState().nodePick).toEqual({ id: null, seq: 3 });
  });

  it("counts no pick for a stage the canvas wrote", () => {
    const s = useGraphStore.getState();
    s.select("x");
    const before = useGraphStore.getState().nodePick;
    s.setStage({ selection: "y", pinned: false, list: null });
    expect(useGraphStore.getState().selection).toBe("y");
    expect(useGraphStore.getState().nodePick).toBe(before);
  });
});
