/**
 * graph-data.vitest.ts -- Vitest unit tests for the loadGraph() seam in
 * ui/frontend/src/lib/graph-data.ts.
 *
 * Strategy:
 *   - Live path: stub window.go with a GraphForArtifact mock via vi.stubGlobal,
 *     then call loadGraph() and assert the returned GraphDTO maps correctly.
 *   - Fallback path: remove window.go (or do not install it), confirm loadGraph()
 *     returns the normalGraph mock fixture data.
 *
 * This test file never contacts the live Wails backend (http://localhost:34917).
 * Live-backend integration is owned by Playwright specs.
 *
 * @vitest-environment jsdom
 */

/// <reference types="vitest/globals" />

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  loadGraph,
  isWailsAvailable,
  DEFAULT_ARTIFACT_ID,
  DEFAULT_BRANCH,
} from "../../src/lib/graph-data";

// ---------------------------------------------------------------------------
// Shared cleanup
// ---------------------------------------------------------------------------

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/** Builds a minimal window.go.main.App stub with GraphForArtifact. */
function installGraphStub(overrides?: {
  nodes?: Array<{ id: string; label?: string; x: number; y: number }>;
  edges?: Array<{
    id: string;
    source: string;
    target: string;
    label?: string;
  }>;
  metadata?: {
    totalNodeCount: number;
    totalEdgeCount: number;
    returnedNodeCount: number;
    returnedEdgeCount: number;
  };
  reject?: boolean;
}): ReturnType<typeof vi.fn> {
  const stub = vi.fn();
  if (overrides?.reject) {
    stub.mockRejectedValue(new Error("GraphForArtifact IPC failed"));
  } else {
    stub.mockResolvedValue({
      nodes: overrides?.nodes ?? [
        { id: "n1", label: "Node1", x: 60, y: 60 },
        { id: "n2", label: "Node2", x: 60, y: 148 },
      ],
      edges: overrides?.edges ?? [],
      metadata: overrides?.metadata ?? {
        totalNodeCount: 2,
        totalEdgeCount: 0,
        returnedNodeCount: 2,
        returnedEdgeCount: 0,
      },
    });
  }
  vi.stubGlobal("go", {
    main: { App: { GraphForArtifact: stub } },
  });
  return stub;
}

// ---------------------------------------------------------------------------
// isWailsAvailable
// ---------------------------------------------------------------------------

describe("isWailsAvailable", () => {
  it("returns false when window.go is absent", () => {
    // No stub installed -- window.go is undefined in jsdom.
    expect(isWailsAvailable()).toBe(false);
  });

  it("returns true when window.go.main.App.GraphForArtifact is a function", () => {
    installGraphStub();
    expect(isWailsAvailable()).toBe(true);
  });

  it("returns false when GraphForArtifact is not a function", () => {
    vi.stubGlobal("go", { main: { App: { GraphForArtifact: "not-a-function" } } });
    expect(isWailsAvailable()).toBe(false);
  });
});

// ---------------------------------------------------------------------------
// loadGraph -- live path (Wails binding available)
// ---------------------------------------------------------------------------

describe("loadGraph live path", () => {
  it("calls GraphForArtifact with default artifact id and branch", async () => {
    const stub = installGraphStub();
    await loadGraph();
    expect(stub).toHaveBeenCalledTimes(1);
    // Wails v2 IPC forwards JS args positionally: arg1=context (undefined),
    // arg2=artifactID, arg3=branch. Validates the correct 3-arg calling convention.
    expect(stub).toHaveBeenCalledWith(undefined, DEFAULT_ARTIFACT_ID, DEFAULT_BRANCH);
  });

  it("calls GraphForArtifact with the supplied artifact id and branch", async () => {
    const stub = installGraphStub();
    await loadGraph("github.com/foo/bar", "my-branch");
    // Context slot (arg1) must be undefined per Wails v2 positional-forwarding convention.
    expect(stub).toHaveBeenCalledWith(undefined, "github.com/foo/bar", "my-branch");
  });

  it("maps nodes from the binding response to GraphNode shape", async () => {
    installGraphStub({
      nodes: [
        { id: "pkg/foo", label: "pkg/foo", x: 60, y: 60 },
        { id: "pkg/bar", x: 200, y: 60 },
      ],
    });
    const dto = await loadGraph();
    expect(dto.nodes).toHaveLength(2);
    expect(dto.nodes[0]).toMatchObject({ id: "pkg/foo", label: "pkg/foo", x: 60, y: 60 });
    expect(dto.nodes[1]).toMatchObject({ id: "pkg/bar", x: 200, y: 60 });
  });

  it("returns empty edges array when binding returns no edges", async () => {
    installGraphStub({ edges: [] });
    const dto = await loadGraph();
    expect(dto.edges).toEqual([]);
  });

  it("maps edges from the binding response to GraphEdge shape", async () => {
    installGraphStub({
      edges: [
        { id: "pkg/foo->pkg/bar:imports", source: "pkg/foo", target: "pkg/bar", label: "imports" },
        { id: "pkg/bar->pkg/baz:calls", source: "pkg/bar", target: "pkg/baz", label: "calls" },
      ],
      metadata: {
        totalNodeCount: 2,
        totalEdgeCount: 2,
        returnedNodeCount: 2,
        returnedEdgeCount: 2,
      },
    });
    const dto = await loadGraph();
    expect(dto.edges).toHaveLength(2);
    expect(dto.edges[0]).toMatchObject({
      id: "pkg/foo->pkg/bar:imports",
      source: "pkg/foo",
      target: "pkg/bar",
      label: "imports",
    });
    expect(dto.edges[1]).toMatchObject({
      id: "pkg/bar->pkg/baz:calls",
      source: "pkg/bar",
      target: "pkg/baz",
      label: "calls",
    });
    // Metadata edge counts must flow through.
    expect(dto.metadata.totalEdgeCount).toBe(2);
    expect(dto.metadata.returnedEdgeCount).toBe(2);
  });

  it("maps metadata counts from the binding response", async () => {
    installGraphStub({
      metadata: {
        totalNodeCount: 5,
        totalEdgeCount: 0,
        returnedNodeCount: 5,
        returnedEdgeCount: 0,
      },
    });
    const dto = await loadGraph();
    expect(dto.metadata.totalNodeCount).toBe(5);
    expect(dto.metadata.returnedNodeCount).toBe(5);
    expect(dto.metadata.totalEdgeCount).toBe(0);
  });

  it("propagates IPC errors so callers can handle them", async () => {
    installGraphStub({ reject: true });
    await expect(loadGraph()).rejects.toThrow("GraphForArtifact IPC failed");
  });
});

// ---------------------------------------------------------------------------
// loadGraph -- fallback path (no Wails binding)
// ---------------------------------------------------------------------------

describe("loadGraph fallback path", () => {
  it("returns normalGraph mock when window.go is absent", async () => {
    // No stub installed -- window.go is undefined.
    const dto = await loadGraph();
    // normalGraph has 22 nodes per fixtures/mockGraph.ts.
    expect(dto.nodes.length).toBeGreaterThan(0);
    // Legacy ids must be present (graph-view pw spec depends on them).
    const ids = dto.nodes.map((n) => n.id);
    expect(ids).toContain("n1");
    expect(ids).toContain("n2");
  });

  it("fallback DTO nodes have numeric x and y", async () => {
    const dto = await loadGraph();
    for (const node of dto.nodes) {
      expect(typeof node.x).toBe("number");
      expect(typeof node.y).toBe("number");
    }
  });
});
