/**
 * ArtifactList.vitest.tsx — Vitest component coverage for ArtifactList.
 *
 * Strategy:
 *   - goStub stubs window.go so ListArtifacts IPC goes through the stub.
 *   - Tests exercise: loading state, ready state (items rendered), empty
 *     state (no artifacts returned), error state.
 *
 * Coverage:
 *   1. Loading state: aria-busy=true while resource pending.
 *   2. Ready state: list items rendered for each artifact.
 *   3. Empty state: status message shown when no artifacts returned.
 *   4. Error state: [role=alert][data-tone=error] on ListArtifacts failure.
 *
 * @vitest-environment jsdom
 */

/// <reference types="vitest/globals" />

import { render, createComponent } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ArtifactList from "../../src/components/ArtifactList";
import { installGoStub, removeGoStub } from "./go-stub";

// ---------------------------------------------------------------------------
// Render helper
// ---------------------------------------------------------------------------

function mountArtifactList(): { container: HTMLDivElement; dispose: () => void } {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const dispose = render(
    () => createComponent(ArtifactList, {}),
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

describe("ArtifactList — loading state", () => {
  it("renders loading indicator with aria-busy=true while ListArtifacts is pending", () => {
    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          ListArtifacts: vi.fn(() => new Promise(() => {})),
        },
      },
    });

    const { container } = mountArtifactList();

    const wrap = container.querySelector('[data-testid="artifact-list"]');
    expect(wrap).not.toBeNull();
    expect(wrap?.getAttribute("data-state")).toBe("loading");

    const loading = container.querySelector('[aria-busy="true"]');
    expect(loading).not.toBeNull();
  });
});

describe("ArtifactList — ready state", () => {
  it("renders data-state=ready and a list item for each artifact", async () => {
    // goStub ListArtifacts returns 1 artifact.
    const { container } = mountArtifactList();

    await vi.waitFor(
      () => {
        const wrap = container.querySelector('[data-testid="artifact-list"]');
        expect(wrap?.getAttribute("data-state")).toBe("ready");
      },
      { timeout: 3000 },
    );

    // Should render the artifact list with at least one item.
    const items = container.querySelectorAll("[data-artifact-id]");
    expect(items.length).toBeGreaterThan(0);
  });

  it("renders the artifactID and branch for each item", async () => {
    const { container } = mountArtifactList();

    await vi.waitFor(
      () => {
        const wrap = container.querySelector('[data-testid="artifact-list"]');
        expect(wrap?.getAttribute("data-state")).toBe("ready");
      },
      { timeout: 3000 },
    );

    // The goStub returns: artifactID=github.com/evanmschultz/hylla, branch=polyglot-foundation
    expect(container.textContent).toContain("github.com/evanmschultz/hylla");
    expect(container.textContent).toContain("polyglot-foundation");
  });
});

describe("ArtifactList — empty state", () => {
  it("shows the empty status message when ListArtifacts returns an empty array", async () => {
    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          ListArtifacts: vi.fn(() => Promise.resolve([])),
        },
      },
    });

    const { container } = mountArtifactList();

    await vi.waitFor(
      () => {
        expect(container.textContent).toContain("No artifacts");
      },
      { timeout: 3000 },
    );
  });
});

describe("ArtifactList — error state", () => {
  it("renders [role=alert][data-tone=error] when ListArtifacts rejects", async () => {
    suppressedErrors.add("artifactlist-boom");

    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          ListArtifacts: vi.fn(async () => {
            throw new Error("artifactlist-boom");
          }),
        },
      },
    });

    const { container } = mountArtifactList();

    await vi.waitFor(
      () => {
        const alert = container.querySelector('[role="alert"][data-tone="error"]');
        expect(alert).not.toBeNull();
      },
      { timeout: 3000 },
    );
  });
});
