/**
 * DashboardSummary.vitest.tsx — Vitest component coverage for DashboardSummary.
 *
 * Strategy:
 *   - goStub stubs window.go so ListArtifacts IPC goes through the stub.
 *   - Tests exercise: loading state, ready state (artifact count rendered),
 *     error state, navigation links present.
 *
 * Coverage:
 *   1. Loading state: aria-busy=true while resource pending.
 *   2. Ready state: artifact count reflects goStub list length.
 *   3. Error state: [role=alert][data-tone=error] on ListArtifacts failure.
 *   4. Nav links to /artifacts and /graphs always rendered.
 *
 * @vitest-environment jsdom
 */

/// <reference types="vitest/globals" />

import { render, createComponent } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import DashboardSummary from "../../src/components/DashboardSummary";
import { installGoStub, removeGoStub } from "./go-stub";

// ---------------------------------------------------------------------------
// Render helper
// ---------------------------------------------------------------------------

function mountDashboardSummary(): { container: HTMLDivElement; dispose: () => void } {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const dispose = render(
    () => createComponent(DashboardSummary, {}),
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

describe("DashboardSummary — loading state", () => {
  it("renders data-state=loading with aria-busy=true while ListArtifacts is pending", () => {
    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          ListArtifacts: vi.fn(() => new Promise(() => {})),
        },
      },
    });

    const { container } = mountDashboardSummary();

    const summary = container.querySelector('[data-testid="dashboard-summary"]');
    expect(summary).not.toBeNull();
    expect(summary?.getAttribute("data-state")).toBe("loading");

    const loading = container.querySelector('[aria-busy="true"]');
    expect(loading).not.toBeNull();
  });
});

describe("DashboardSummary — ready state", () => {
  it("renders artifact count from goStub ListArtifacts (1 artifact)", async () => {
    // goStub returns 1 artifact.
    const { container } = mountDashboardSummary();

    await vi.waitFor(
      () => {
        const summary = container.querySelector('[data-testid="dashboard-summary"]');
        expect(summary?.getAttribute("data-state")).toBe("ready");
      },
      { timeout: 3000 },
    );

    const countEl = container.querySelector('[data-testid="artifact-count"]');
    expect(countEl).not.toBeNull();
    expect(countEl?.textContent?.trim()).toBe("1");
  });

  it("shows count=0 when ListArtifacts returns empty array", async () => {
    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          ListArtifacts: vi.fn(() => Promise.resolve([])),
        },
      },
    });

    const { container } = mountDashboardSummary();

    await vi.waitFor(
      () => {
        const summary = container.querySelector('[data-testid="dashboard-summary"]');
        expect(summary?.getAttribute("data-state")).toBe("ready");
      },
      { timeout: 3000 },
    );

    const countEl = container.querySelector('[data-testid="artifact-count"]');
    expect(countEl?.textContent?.trim()).toBe("0");
  });
});

describe("DashboardSummary — error state", () => {
  it("renders [role=alert][data-tone=error] when ListArtifacts rejects", async () => {
    suppressedErrors.add("dashboard-boom");

    vi.stubGlobal("go", {
      main: {
        App: {
          ...window.go.main.App,
          ListArtifacts: vi.fn(async () => {
            throw new Error("dashboard-boom");
          }),
        },
      },
    });

    const { container } = mountDashboardSummary();

    await vi.waitFor(
      () => {
        const alert = container.querySelector('[role="alert"][data-tone="error"]');
        expect(alert).not.toBeNull();
      },
      { timeout: 3000 },
    );
  });
});

describe("DashboardSummary — navigation links", () => {
  it("renders links to /artifacts and /graphs regardless of load state", () => {
    const { container } = mountDashboardSummary();

    const links = container.querySelectorAll("a");
    const hrefs = Array.from(links).map((a) => a.getAttribute("href") ?? "");
    expect(hrefs).toContain("/artifacts");
    expect(hrefs).toContain("/graphs");
  });
});
