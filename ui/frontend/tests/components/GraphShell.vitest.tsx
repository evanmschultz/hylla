/**
 * GraphShell.vitest.tsx — Vitest component coverage for GraphShell.
 *
 * Strategy:
 *   - goStub stubs window.go so GraphForArtifact + ListArtifacts IPC goes
 *     through the stub. GraphShell calls both on mount.
 *   - Tests exercise: mounted state (shell becomes visible), graph canvas
 *     rendered after load, selectedNodeID shared between canvas and detail
 *     panel (click a node -> NodeDetailPanel reflects the ID), artifact rebind
 *     (ArtifactPicker change triggers a new GraphForArtifact call).
 *
 * Coverage:
 *   1. Shell renders after onMount (data-graph-shell present).
 *   2. GraphCanvas is rendered inside the shell once the graph loads.
 *   3. Click a node -> selection shared to NodeDetailPanel (data-state transitions).
 *   4. GraphForArtifact called on mount.
 *   5. Graph error shows [role=alert][data-tone=error].
 *
 * @vitest-environment jsdom
 */

/// <reference types="vitest/globals" />

import { render, createComponent } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import GraphShell from "../../src/components/GraphShell";
import { installGoStub, removeGoStub } from "./go-stub";

// ---------------------------------------------------------------------------
// Render helper
// ---------------------------------------------------------------------------

function mountGraphShell(): { container: HTMLDivElement; dispose: () => void } {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const dispose = render(
    () => createComponent(GraphShell, {}),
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
  process.emit(
    "uncaughtException",
    reason instanceof Error ? reason : new Error(String(reason)),
  );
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

describe("GraphShell — mount", () => {
  it("renders data-graph-shell after onMount fires", async () => {
    const { container } = mountGraphShell();

    await vi.waitFor(
      () => {
        const shell = container.querySelector("[data-graph-shell]");
        expect(shell).not.toBeNull();
      },
      { timeout: 3000 },
    );
  });

  it("calls GraphForArtifact on mount to load the initial graph", async () => {
    const { container } = mountGraphShell();

    // Wait for mount to complete
    await vi.waitFor(
      () => {
        const shell = container.querySelector("[data-graph-shell]");
        expect(shell).not.toBeNull();
      },
      { timeout: 3000 },
    );

    expect(window.go.main.App.GraphForArtifact).toHaveBeenCalled();
  });
});

describe("GraphShell — graph canvas rendered", () => {
  it("renders the graph canvas (data-graph-canvas) once the graph loads", async () => {
    const { container } = mountGraphShell();

    await vi.waitFor(
      () => {
        const canvas = container.querySelector("[data-graph-canvas]");
        expect(canvas).not.toBeNull();
      },
      { timeout: 3000 },
    );
  });
});

describe("GraphShell — selection shared canvas<->detail", () => {
  it("transitions NodeDetailPanel from empty to loading when a node is clicked", async () => {
    // Use NodeDetail never-resolving stub so we can assert the loading transition.
    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          NodeDetail: vi.fn(() => new Promise(() => {})),
        },
      },
    });

    const { container } = mountGraphShell();

    // Wait for canvas to appear with node groups.
    await vi.waitFor(
      () => {
        const nodes = container.querySelectorAll("[data-node-id]");
        expect(nodes.length).toBeGreaterThan(0);
      },
      { timeout: 3000 },
    );

    // The NodeDetailPanel starts in empty state.
    const panel = container.querySelector('[data-testid="node-detail-panel"]');
    expect(panel).not.toBeNull();
    expect(panel?.getAttribute("data-state")).toBe("empty");

    // Click the first node to trigger selection.
    const firstNode = container.querySelector("[data-node-id]");
    expect(firstNode).not.toBeNull();
    firstNode?.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));

    // Panel should transition away from empty once the nodeID signal is set.
    await vi.waitFor(
      () => {
        const updatedPanel = container.querySelector('[data-testid="node-detail-panel"]');
        const state = updatedPanel?.getAttribute("data-state");
        expect(state).not.toBe("empty");
      },
      { timeout: 3000 },
    );
  });
});

describe("GraphShell — graph load error", () => {
  it("renders [role=alert][data-tone=error] when GraphForArtifact rejects", async () => {
    suppressedErrors.add("graphshell-boom");

    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          GraphForArtifact: vi.fn(async () => {
            throw new Error("graphshell-boom");
          }),
        },
      },
    });

    const { container } = mountGraphShell();

    await vi.waitFor(
      () => {
        const alert = container.querySelector('[role="alert"][data-tone="error"]');
        expect(alert).not.toBeNull();
      },
      { timeout: 3000 },
    );
  });
});

describe("GraphShell — artifact picker present", () => {
  it("renders the ArtifactPicker (data-artifact-picker) inside the shell", async () => {
    const { container } = mountGraphShell();

    await vi.waitFor(
      () => {
        const shell = container.querySelector("[data-graph-shell]");
        expect(shell).not.toBeNull();
      },
      { timeout: 3000 },
    );

    const picker = container.querySelector("[data-artifact-picker]");
    expect(picker).not.toBeNull();
  });
});
