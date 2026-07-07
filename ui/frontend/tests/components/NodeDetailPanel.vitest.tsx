/**
 * NodeDetailPanel.vitest.tsx — Vitest component coverage for NodeDetailPanel.
 *
 * Strategy:
 *   - goStub stubs window.go so NodeDetail IPC goes through the stub.
 *   - Tests exercise: empty state (nodeID=null), loading state, ready state
 *     (renders kind/summary/docstring/content/provenance), doc.Page empty
 *     page-image placeholder, error state.
 *
 * Coverage:
 *   1. Empty state when nodeID is null.
 *   2. Loading state: data-state=loading while resource pending.
 *   3. Ready state: renders kind, summary, docstring, content, provenance.
 *   4. doc.Page node: renders page-image placeholder.
 *   5. Error state: [role=alert][data-tone=error] on NodeDetail failure.
 *
 * @vitest-environment jsdom
 */

/// <reference types="vitest/globals" />

import { render, createComponent } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import NodeDetailPanel from "../../src/components/NodeDetailPanel";
import { installGoStub, removeGoStub } from "./go-stub";

// ---------------------------------------------------------------------------
// Render helpers
// ---------------------------------------------------------------------------

function mountNodeDetailPanel(nodeID: string | null): {
  container: HTMLDivElement;
  dispose: () => void;
} {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const dispose = render(
    () =>
      createComponent(NodeDetailPanel, {
        artifactID: "github.com/evanmschultz/hylla",
        branch: "polyglot-foundation",
        nodeID,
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

describe("NodeDetailPanel — empty state", () => {
  it("renders empty state and data-state=empty when nodeID is null", () => {
    const { container } = mountNodeDetailPanel(null);

    const panel = container.querySelector('[data-testid="node-detail-panel"]');
    expect(panel).not.toBeNull();
    expect(panel?.getAttribute("data-state")).toBe("empty");

    // Should show the empty state prompt.
    expect(container.textContent).toContain("Select a node");
  });
});

describe("NodeDetailPanel — loading state", () => {
  it("renders data-state=loading while NodeDetail is pending", () => {
    // Override NodeDetail to never resolve.
    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          NodeDetail: vi.fn(() => new Promise(() => {})),
        },
      },
    });

    const { container } = mountNodeDetailPanel("n1");

    const panel = container.querySelector('[data-testid="node-detail-panel"]');
    expect(panel?.getAttribute("data-state")).toBe("loading");
  });
});

describe("NodeDetailPanel — ready state", () => {
  it("renders kind, summary, docstring, content, provenance from NodeDetail stub", async () => {
    // goStub NodeDetail returns: kind=code.Interface, summary, content, docstring, provenance
    const { container } = mountNodeDetailPanel("n1");

    await vi.waitFor(() => {
      const panel = container.querySelector('[data-testid="node-detail-panel"]');
      expect(panel?.getAttribute("data-state")).toBe("ready");
    }, { timeout: 3000 });

    // Kind badge
    const kindEl = container.querySelector("[data-node-kind]");
    expect(kindEl?.textContent?.trim()).toBe("code.Interface");

    // Summary
    expect(container.textContent).toContain("Stub node summary");

    // Docstring section
    const docstring = container.querySelector('[data-testid="node-detail-docstring"]');
    expect(docstring).not.toBeNull();
    expect(docstring?.textContent).toContain("StubInterface is used in tests.");

    // Content section
    const content = container.querySelector('[data-testid="node-detail-content"]');
    expect(content).not.toBeNull();
    expect(content?.textContent).toContain("StubInterface");

    // Provenance
    const prov = container.querySelector('[data-testid="node-detail-provenance"]');
    expect(prov).not.toBeNull();
    expect(prov?.textContent).toContain("internal/stub/stub.go");
  });
});

describe("NodeDetailPanel — doc.Page node", () => {
  it("renders the page-image placeholder for doc.Page nodes", async () => {
    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          NodeDetail: vi.fn(() =>
            Promise.resolve({
              id: "doc-page-1",
              kind: "doc.Page",
              summary: "A documentation page",
              content: "Page content here",
              docstring: "",
              provenance: "docs/page.md:1",
            }),
          ),
        },
      },
    });

    const { container } = mountNodeDetailPanel("doc-page-1");

    await vi.waitFor(() => {
      const panel = container.querySelector('[data-testid="node-detail-panel"]');
      expect(panel?.getAttribute("data-state")).toBe("ready");
    }, { timeout: 3000 });

    // Page image placeholder should be present for doc.Page.
    const placeholder = container.querySelector(
      '[data-testid="node-detail-page-image-placeholder"]',
    );
    expect(placeholder).not.toBeNull();
  });

  it("does NOT render the page-image placeholder for code.* nodes", async () => {
    // Default goStub returns kind=code.Interface → no placeholder.
    const { container } = mountNodeDetailPanel("n1");

    await vi.waitFor(() => {
      const panel = container.querySelector('[data-testid="node-detail-panel"]');
      expect(panel?.getAttribute("data-state")).toBe("ready");
    }, { timeout: 3000 });

    const placeholder = container.querySelector(
      '[data-testid="node-detail-page-image-placeholder"]',
    );
    expect(placeholder).toBeNull();
  });
});

describe("NodeDetailPanel — error state", () => {
  it("renders [role=alert][data-tone=error] when NodeDetail rejects", async () => {
    suppressedErrors.add("nodedetail-boom");

    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          NodeDetail: vi.fn(async () => {
            throw new Error("nodedetail-boom");
          }),
        },
      },
    });

    const { container } = mountNodeDetailPanel("err-node");

    await vi.waitFor(
      () => {
        const panel = container.querySelector('[data-testid="node-detail-panel"]');
        expect(panel?.getAttribute("data-state")).toBe("error");
      },
      { timeout: 3000 },
    );

    const alert = container.querySelector('[role="alert"][data-tone="error"]');
    expect(alert).not.toBeNull();
  });
});
