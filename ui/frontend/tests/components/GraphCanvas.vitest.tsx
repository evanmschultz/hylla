/**
 * GraphCanvas.vitest.tsx — Vitest component coverage for GraphCanvas.
 *
 * Strategy:
 *   - `window.go` is stubbed via goStub / vi.stubGlobal so isWailsAvailable()
 *     returns true and IPC calls go through the stub.
 *   - GraphCanvas receives initial graphData from normalGraph (via graph-data
 *     loadGraph, but we pass the fixture directly as a prop).
 *   - Click-expand test: goStub.main.App.Neighbors is overridden per-test to
 *     return a deterministic neighbor and verifies the new node appears in the
 *     DOM after the async expand.
 *
 * Coverage:
 *   1. Node kind coloring: data-node-kind attribute set correctly.
 *   2. Click-select: aria-pressed toggles on the clicked node.
 *   3. Click-expand (double-click same node): Neighbors called; new node
 *      merged into the graph.
 *   4. Keyboard activation (Enter): same as click.
 *   5. Error → [role=alert][data-tone=error] on Neighbors failure.
 *
 * @vitest-environment jsdom
 */

/// <reference types="vitest/globals" />

import { render, createComponent } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import GraphCanvas from "../../src/components/GraphCanvas";
import { normalGraph } from "../../src/fixtures/mockGraph";
import { installGoStub, removeGoStub } from "./go-stub";

// ---------------------------------------------------------------------------
// Render helper
// ---------------------------------------------------------------------------

function mountGraphCanvas(): { container: HTMLDivElement; dispose: () => void } {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const dispose = render(
    () =>
      createComponent(GraphCanvas, {
        graphData: normalGraph,
        artifactID: "github.com/evanmschultz/hylla",
        branch: "polyglot-foundation",
        onSelect: vi.fn(),
      }),
    container,
  );
  return { container, dispose };
}

/** Dispatches a click event on an SVG/HTML element (jsdom-compatible). */
function clickElement(el: Element | null): void {
  if (!el) return;
  el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
}

function cleanupAll(): void {
  document.body.innerHTML = "";
}

// ---------------------------------------------------------------------------
// Lifecycle
// ---------------------------------------------------------------------------

beforeEach(() => {
  installGoStub();
});

afterEach(() => {
  cleanupAll();
  removeGoStub();
  vi.clearAllMocks();
});

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("GraphCanvas — node kind coloring", () => {
  it("sets data-node-kind attribute on each node group", () => {
    const { container } = mountGraphCanvas();

    // normalGraph nodes have kind fields (code.Package, code.Struct, etc.)
    const nodeGroups = container.querySelectorAll("[data-node-id]");
    expect(nodeGroups.length).toBe(normalGraph.nodes.length);

    // First node in normalGraph is n1 / code.Package
    const n1 = container.querySelector('[data-node-id="n1"]');
    expect(n1).not.toBeNull();
    expect(n1?.getAttribute("data-node-kind")).toBe("code.Package");
  });

  it("different kind prefixes produce different node-kind attributes", () => {
    const { container } = mountGraphCanvas();

    // n13 = ports.ArtifactStore / code.Interface
    const n13 = container.querySelector('[data-node-id="n13"]');
    expect(n13?.getAttribute("data-node-kind")).toBe("code.Interface");
  });
});

describe("GraphCanvas — click to select", () => {
  it("sets aria-pressed=true on the clicked node", async () => {
    const { container } = mountGraphCanvas();

    const n1 = container.querySelector('[data-node-id="n1"]') as Element | null;
    expect(n1).not.toBeNull();

    // Before click: aria-pressed=false
    expect(n1?.getAttribute("aria-pressed")).toBe("false");

    clickElement(n1);

    // After click: aria-pressed=true
    await vi.waitFor(() => {
      expect(n1?.getAttribute("aria-pressed")).toBe("true");
    });
  });

  it("deselects the previous node and selects the new one on subsequent clicks", async () => {
    const { container } = mountGraphCanvas();

    const n1 = container.querySelector('[data-node-id="n1"]') as Element | null;
    const n2 = container.querySelector('[data-node-id="n2"]') as Element | null;
    expect(n1).not.toBeNull();
    expect(n2).not.toBeNull();

    clickElement(n1);
    await vi.waitFor(() => {
      expect(n1?.getAttribute("aria-pressed")).toBe("true");
    });

    // Click a different node — n1 deselects, n2 selects.
    clickElement(n2);
    await vi.waitFor(() => {
      expect(n2?.getAttribute("aria-pressed")).toBe("true");
    });
    expect(n1?.getAttribute("aria-pressed")).toBe("false");
  });
});

describe("GraphCanvas — click to expand (Neighbors)", () => {
  it("merges neighbor nodes into the graph after clicking a selected node", async () => {
    const { container } = mountGraphCanvas();

    const n1 = container.querySelector('[data-node-id="n1"]') as Element | null;
    expect(n1).not.toBeNull();

    // First click: select.
    clickElement(n1);
    await vi.waitFor(() => {
      expect(n1?.getAttribute("aria-pressed")).toBe("true");
    });

    const initialNodeCount = container.querySelectorAll("[data-node-id]").length;
    expect(initialNodeCount).toBe(normalGraph.nodes.length);

    // Second click on same node: expand. goStub.Neighbors returns 1 new neighbor.
    clickElement(n1);

    await vi.waitFor(() => {
      const nodeCount = container.querySelectorAll("[data-node-id]").length;
      expect(nodeCount).toBeGreaterThan(initialNodeCount);
    }, { timeout: 3000 });

    // The neighbor returned by goStub has id "n1-neighbor"
    const neighbor = container.querySelector('[data-node-id="n1-neighbor"]');
    expect(neighbor).not.toBeNull();
  });

  it("shows [role=alert][data-tone=error] when Neighbors rejects", async () => {
    // Override Neighbors stub to reject.
    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          Neighbors: vi.fn(() => Promise.reject(new Error("ipc-boom"))),
        },
      },
    });

    const { container } = mountGraphCanvas();

    const n1 = container.querySelector('[data-node-id="n1"]') as Element | null;
    clickElement(n1);
    await vi.waitFor(() => expect(n1?.getAttribute("aria-pressed")).toBe("true"));

    // Second click triggers failing expand.
    clickElement(n1);

    await vi.waitFor(
      () => {
        const alert = container.querySelector('[role="alert"][data-tone="error"]');
        expect(alert).not.toBeNull();
      },
      { timeout: 3000 },
    );
  });
});

describe("GraphCanvas — keyboard activation", () => {
  it("activates a node via Enter key (select)", async () => {
    const { container } = mountGraphCanvas();

    const n1 = container.querySelector('[data-node-id="n1"]') as Element | null;
    expect(n1).not.toBeNull();

    // Dispatch a keyboard Enter event.
    const enterEvent = new KeyboardEvent("keydown", { key: "Enter", bubbles: true });
    n1?.dispatchEvent(enterEvent);

    await vi.waitFor(() => {
      expect(n1?.getAttribute("aria-pressed")).toBe("true");
    });
  });
});

describe("GraphCanvas — tiered layout labels", () => {
  it("truncates the visible label to the last path segment", () => {
    const { container } = mountGraphCanvas();

    // normalGraph n1 label is "cmd/hylla" → visible text should be "hylla".
    const n1 = container.querySelector('[data-node-id="n1"]');
    expect(n1).not.toBeNull();
    const text = n1?.querySelector("text.graph-node-label");
    expect(text?.textContent).toBe("hylla");
  });

  it("keeps the full label in a <title> tooltip", () => {
    const { container } = mountGraphCanvas();

    const n1 = container.querySelector('[data-node-id="n1"]');
    const title = n1?.querySelector("title");
    expect(title?.textContent).toBe("cmd/hylla");
  });

  it("positions nodes on a non-overlapping grid (distinct coordinates)", () => {
    const { container } = mountGraphCanvas();

    const rects = Array.from(
      container.querySelectorAll("[data-node-id] rect.graph-node-rect"),
    );
    const coords = new Set(
      rects.map((r) => `${r.getAttribute("x")},${r.getAttribute("y")}`),
    );
    // Every node rect must land at a unique (x,y) — no stacked overlaps.
    expect(coords.size).toBe(rects.length);
  });
});

describe("GraphCanvas — edge rendering", () => {
  it("renders all edges from normalGraph", () => {
    const { container } = mountGraphCanvas();

    const edgeGroups = container.querySelectorAll("[data-edge-id]");
    expect(edgeGroups.length).toBe(normalGraph.edges.length);
  });

  it("renders the SVG element with correct role and aria attributes", () => {
    const { container } = mountGraphCanvas();

    const svg = container.querySelector("svg");
    expect(svg).not.toBeNull();
    expect(svg?.getAttribute("role")).toBe("application");
    const labelledBy = svg?.getAttribute("aria-labelledby") ?? "";
    expect(labelledBy).toContain("graph-canvas-title");
    expect(labelledBy).toContain("graph-canvas-desc");
  });
});
