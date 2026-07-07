/**
 * GraphView.vitest.tsx — Vitest component unit tests for GraphView.
 *
 * Tests the DTO-driven GraphView component in isolation using jsdom.
 * GraphView is a pure presenter: it takes `graphData: GraphDTO` as a prop and
 * renders deterministic SVG. No Wails IPC, no async fetchers — all data
 * flows in through props.
 *
 * Fixtures come from src/fixtures/mockGraph.ts (normalGraph, largeGraph,
 * errorGraph). Components NEVER import fixtures directly — only test files do.
 *
 * Coverage:
 *   1. Correct node count rendered from normalGraph.
 *   2. Correct edge count rendered from normalGraph.
 *   3. Empty/error graph: no SVG, shows status message.
 *   4. Cap indicator ("Showing N of M nodes") for largeGraph.
 *   5. Windowing bar absent when all counts match (normalGraph).
 *   6. Node labels appear in the DOM (aria-label on <g>).
 *   7. SVG a11y attributes: role="img", aria-labelledby, <title>, <desc>.
 *
 * @vitest-environment jsdom
 */

/// <reference types="vitest/globals" />

import { render, createComponent } from "solid-js/web";
import { afterEach, describe, expect, it } from "vitest";
import GraphView from "../../src/components/GraphView";
import { normalGraph, largeGraph, errorGraph } from "../../src/fixtures/mockGraph";
import type { GraphDTO } from "../../src/lib/graph-data";

// ─── Render helper ────────────────────────────────────────────────────────────

function mountGraphView(graphData: GraphDTO): {
  container: HTMLDivElement;
  dispose: () => void;
} {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const dispose = render(
    () => createComponent(GraphView, { graphData }),
    container,
  );
  return { container, dispose };
}

function cleanupAll(): void {
  document.body.innerHTML = "";
}

afterEach(() => {
  cleanupAll();
});

// ─── Tests ────────────────────────────────────────────────────────────────────

describe("GraphView — DTO-driven rendering (normalGraph)", () => {
  it("renders the correct number of nodes from normalGraph", () => {
    const { container } = mountGraphView(normalGraph);

    const nodeGroups = container.querySelectorAll("[data-node-id]");
    expect(nodeGroups.length).toBe(normalGraph.nodes.length);
  });

  it("renders the correct number of edges from normalGraph", () => {
    const { container } = mountGraphView(normalGraph);

    const edgeGroups = container.querySelectorAll("[data-edge-id]");
    expect(edgeGroups.length).toBe(normalGraph.edges.length);
  });

  it("includes legacy node ids n1, n2, n3 (backward-compat with pw spec)", () => {
    const { container } = mountGraphView(normalGraph);

    for (const id of ["n1", "n2", "n3"]) {
      const node = container.querySelector(`[data-node-id="${id}"]`);
      expect(node, `node ${id} must be present`).not.toBeNull();
    }
  });

  it("includes legacy edge ids e1, e2 (backward-compat with pw spec)", () => {
    const { container } = mountGraphView(normalGraph);

    for (const id of ["e1", "e2"]) {
      const edge = container.querySelector(`[data-edge-id="${id}"]`);
      expect(edge, `edge ${id} must be present`).not.toBeNull();
    }
  });

  it("does NOT render the windowing bar when all counts match", () => {
    const { container } = mountGraphView(normalGraph);

    // normalGraph: returned counts equal total counts → no windowing.
    const bar = container.querySelector(".graph-view-window-bar");
    expect(bar).toBeNull();
  });

  it("node <g> elements carry aria-label with the node label", () => {
    const { container } = mountGraphView(normalGraph);

    const n1 = container.querySelector('[data-node-id="n1"]');
    expect(n1).not.toBeNull();
    const ariaLabel = n1?.getAttribute("aria-label") ?? "";
    expect(ariaLabel).toBe("cmd/hylla");
  });

  it("SVG carries role=img and aria-labelledby referencing title + desc", () => {
    const { container } = mountGraphView(normalGraph);

    const svg = container.querySelector("svg");
    expect(svg).not.toBeNull();
    expect(svg?.getAttribute("role")).toBe("img");

    const labelledBy = svg?.getAttribute("aria-labelledby") ?? "";
    expect(labelledBy).toContain("graph-view-title");
    expect(labelledBy).toContain("graph-view-desc");

    const title = container.querySelector("#graph-view-title");
    expect(title).not.toBeNull();
    expect((title?.textContent ?? "").trim().length).toBeGreaterThan(0);

    const desc = container.querySelector("#graph-view-desc");
    expect(desc).not.toBeNull();
    expect((desc?.textContent ?? "").trim().length).toBeGreaterThan(0);
  });
});

describe("GraphView — empty/error graph (errorGraph)", () => {
  it("renders no SVG element when the graph is empty", () => {
    const { container } = mountGraphView(errorGraph);

    // errorGraph has 0 nodes → <Show when={nodeCount > 0}> hides the SVG.
    const svg = container.querySelector("svg");
    expect(svg).toBeNull();
  });

  it("renders a status message when the graph is empty", () => {
    const { container } = mountGraphView(errorGraph);

    // Empty state renders a [role="status"] div with descriptive text.
    const status = container.querySelector('[role="status"]');
    expect(status).not.toBeNull();
    expect(status?.textContent?.trim().length).toBeGreaterThan(0);
  });

  it("does not render the [data-graph-view] container as an SVG", () => {
    const { container } = mountGraphView(errorGraph);

    const graphView = container.querySelector("[data-graph-view]");
    expect(graphView).not.toBeNull();
    // The container is a <div>, not a <svg>.
    expect(graphView?.tagName.toLowerCase()).toBe("div");
  });
});

describe("GraphView — cap / windowing indicator (largeGraph)", () => {
  it("renders exactly maxRenderedNodes nodes (cap applied)", () => {
    const { container } = mountGraphView(largeGraph);

    const nodeGroups = container.querySelectorAll("[data-node-id]");
    // largeGraph has returnedNodeCount=80 (capped from 160).
    expect(nodeGroups.length).toBe(largeGraph.metadata.returnedNodeCount);
  });

  it("renders exactly maxRenderedEdges edges (cap applied)", () => {
    const { container } = mountGraphView(largeGraph);

    const edgeGroups = container.querySelectorAll("[data-edge-id]");
    expect(edgeGroups.length).toBe(largeGraph.metadata.returnedEdgeCount);
  });

  it("renders the windowing bar when returned < total counts", () => {
    const { container } = mountGraphView(largeGraph);

    // largeGraph: returnedNodeCount(80) < totalNodeCount(160).
    const bar = container.querySelector(".graph-view-window-bar");
    expect(bar).not.toBeNull();
  });

  it("windowing bar contains 'Showing N of M nodes' text", () => {
    const { container } = mountGraphView(largeGraph);

    const bar = container.querySelector(".graph-view-window-bar");
    const text = bar?.textContent ?? "";
    expect(text).toContain("Showing");
    expect(text).toContain(String(largeGraph.metadata.returnedNodeCount));
    expect(text).toContain(String(largeGraph.metadata.totalNodeCount));
    expect(text).toContain("nodes");
  });
});
