/**
 * ConceptView.vitest.tsx — Vitest component coverage for ConceptView.
 *
 * Strategy:
 *   - goStub stubs window.go so ConceptsForArtifact IPC goes through the stub.
 *   - Tests exercise: closed state (toggle off), open+loading, open+ready
 *     (concept nodes rendered, analogous-to edges rendered), open+error,
 *     empty concept graph.
 *
 * Coverage:
 *   1. Closed state: concept body not visible; toggle button has aria-expanded=false.
 *   2. Toggle opens the section: aria-expanded=true.
 *   3. Ready state: concept nodes rendered (data-concept-node-id).
 *   4. Ready state: analogous-to edges rendered (data-concept-edge-id).
 *   5. Error state: [role=alert][data-tone=error] on ConceptsForArtifact failure.
 *   6. Empty concept graph: status message shown.
 *
 * @vitest-environment jsdom
 */

/// <reference types="vitest/globals" />

import { render, createComponent } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ConceptView from "../../src/components/ConceptView";
import { installGoStub, removeGoStub } from "./go-stub";

// ---------------------------------------------------------------------------
// Render helper
// ---------------------------------------------------------------------------

function mountConceptView(): { container: HTMLDivElement; dispose: () => void } {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const dispose = render(
    () =>
      createComponent(ConceptView, {
        artifactID: "github.com/evanmschultz/hylla",
        branch: "polyglot-foundation",
      }),
    container,
  );
  return { container, dispose };
}

function cleanupAll(): void {
  document.body.innerHTML = "";
}

// ---------------------------------------------------------------------------
// Lifecycle
// ---------------------------------------------------------------------------

const suppressedErrors = new Set<string>();

function suppressUnhandledRejection(reason: unknown): void {
  const msg = reason instanceof Error ? reason.message : String(reason);
  if (suppressedErrors.has(msg)) return;
  process.emit("uncaughtException", reason instanceof Error ? reason : new Error(String(reason)));
}

beforeEach(() => {
  installGoStub();
  process.on("unhandledRejection", suppressUnhandledRejection);
});

afterEach(() => {
  cleanupAll();
  suppressedErrors.clear();
  removeGoStub();
  vi.clearAllMocks();
  process.off("unhandledRejection", suppressUnhandledRejection);
});

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("ConceptView — closed state", () => {
  it("renders the toggle button with aria-expanded=false when closed", () => {
    const { container } = mountConceptView();

    const toggle = container.querySelector("button");
    expect(toggle).not.toBeNull();
    expect(toggle?.getAttribute("aria-expanded")).toBe("false");
  });

  it("does not render the concept panel body when closed", () => {
    const { container } = mountConceptView();

    // The concept body (svg with data-concept-svg) should not be in the DOM.
    const svg = container.querySelector("[data-concept-svg]");
    expect(svg).toBeNull();
  });
});

describe("ConceptView — toggle open", () => {
  it("sets aria-expanded=true and shows the panel after clicking the toggle", async () => {
    const { container } = mountConceptView();

    const toggle = container.querySelector("button") as HTMLElement | null;
    expect(toggle).not.toBeNull();

    toggle?.click();

    await vi.waitFor(() => {
      expect(toggle?.getAttribute("aria-expanded")).toBe("true");
    });
  });

  it("renders concept nodes after toggling open", async () => {
    // goStub ConceptsForArtifact returns 2 concept nodes.
    const { container } = mountConceptView();

    const toggle = container.querySelector("button") as HTMLElement | null;
    toggle?.click();

    await vi.waitFor(
      () => {
        const nodes = container.querySelectorAll("[data-concept-node-id]");
        expect(nodes.length).toBe(2);
      },
      { timeout: 3000 },
    );
  });

  it("renders analogous-to edges after toggling open", async () => {
    // goStub ConceptsForArtifact returns 1 analogous-to edge.
    const { container } = mountConceptView();

    const toggle = container.querySelector("button") as HTMLElement | null;
    toggle?.click();

    await vi.waitFor(
      () => {
        const edges = container.querySelectorAll("[data-concept-edge-id]");
        expect(edges.length).toBe(1);
      },
      { timeout: 3000 },
    );
  });

  it("renders the meta count text after toggling open", async () => {
    const { container } = mountConceptView();

    const toggle = container.querySelector("button") as HTMLElement | null;
    toggle?.click();

    await vi.waitFor(
      () => {
        expect(container.textContent).toContain("2 concepts");
        expect(container.textContent).toContain("analogous-to edge");
      },
      { timeout: 3000 },
    );
  });
});

describe("ConceptView — error state", () => {
  it("renders [role=alert][data-tone=error] when ConceptsForArtifact rejects", async () => {
    suppressedErrors.add("concept-boom");

    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          ConceptsForArtifact: vi.fn(async () => {
            throw new Error("concept-boom");
          }),
        },
      },
    });

    const { container } = mountConceptView();

    const toggle = container.querySelector("button") as HTMLElement | null;
    toggle?.click();

    await vi.waitFor(
      () => {
        const alert = container.querySelector('[role="alert"][data-tone="error"]');
        expect(alert).not.toBeNull();
      },
      { timeout: 3000 },
    );
  });
});

describe("ConceptView — empty concept graph", () => {
  it("renders the empty status message when no concepts are returned", async () => {
    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          ConceptsForArtifact: vi.fn(() =>
            Promise.resolve({
              nodes: [],
              edges: [],
              metadata: { totalNodeCount: 0, totalEdgeCount: 0, returnedNodeCount: 0, returnedEdgeCount: 0 },
            }),
          ),
        },
      },
    });

    const { container } = mountConceptView();

    const toggle = container.querySelector("button") as HTMLElement | null;
    toggle?.click();

    await vi.waitFor(
      () => {
        expect(container.textContent).toContain("No concept nodes found");
      },
      { timeout: 3000 },
    );
  });
});
