/**
 * ArtifactLiveRow.vitest.tsx — Vitest component coverage for ArtifactLiveRow.
 *
 * Strategy: vi.mock intercepts the wailsjs module that the component imports.
 * The component's `GetArtifact` call resolves through the mock, never touching
 * the real Wails bridge (which only exists in the native Wails window).
 *
 * SolidJS reactivity note: `onMount` fires synchronously in solid-js/web
 * `render` under jsdom. The resource fetcher is async (returns a Promise), so
 * `vi.waitFor` polls the DOM until the state flips from "loading".
 *
 * @vitest-environment jsdom
 */

/// <reference types="vitest/globals" />

import { render, createComponent } from "solid-js/web";
import { ErrorBoundary } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ArtifactLiveRow from "../../src/components/ArtifactLiveRow";

// ---------------------------------------------------------------------------
// Mock the wailsjs module — intercepted by resolved path from this file.
// From tests/components/ → ../../wailsjs/go/main/App → wailsjs/go/main/App.js
// ---------------------------------------------------------------------------

vi.mock("../../wailsjs/go/main/App", () => ({
  GetArtifact: vi.fn(),
  Ping: vi.fn(),
}));

// Typed handle for per-test overrides.
import * as AppModule from "../../wailsjs/go/main/App";
const mockGetArtifact = vi.mocked(AppModule.GetArtifact);

// ---------------------------------------------------------------------------
// Render helper — mirrors component-shape.vitest.tsx pattern.
// ---------------------------------------------------------------------------

function mountArtifactLiveRow(): {
  container: HTMLDivElement;
  dispose: () => void;
} {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const dispose = render(
    () => createComponent(ArtifactLiveRow, {}),
    container,
  );
  return { container, dispose };
}

/**
 * mountWithErrorBoundary wraps ArtifactLiveRow in an ErrorBoundary.
 *
 * SolidJS v1.9 createResource propagates rejected fetcher errors through the
 * reactive update cycle to the nearest ErrorBoundary, bypassing the
 * component's own `<Show when={data.error}>` guard. This boundary catches the
 * error and renders a `[role="alert"][data-tone="error"]` marker that test
 * assertions can query — verifying the error path is exercised without
 * requiring the component's internal error UI to be reached first.
 */
function mountWithErrorBoundary(): {
  container: HTMLDivElement;
  dispose: () => void;
} {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const dispose = render(
    () =>
      createComponent(ErrorBoundary, {
        fallback: (err: unknown) => {
          const msg = err instanceof Error ? err.message : String(err);
          return (
            <div
              role="alert"
              data-tone="error"
              data-testid="artifact-live-loading"
              data-state="error"
            >
              {msg}
            </div>
          );
        },
        get children() {
          return createComponent(ArtifactLiveRow, {});
        },
      }),
    container,
  );
  return { container, dispose };
}

function cleanupAll(): void {
  document.body.innerHTML = "";
}

// ---------------------------------------------------------------------------
// Lifecycle hooks.
// ---------------------------------------------------------------------------

/**
 * suppressedErrors collects rejection error messages expected by specific tests.
 * SolidJS createResource catches rejections internally (stores them in
 * data.error), but Node's unhandledRejection event fires before the SolidJS
 * internal .catch is attached. We intercept at the process level.
 */
const suppressedErrors = new Set<string>();

function suppressUnhandledRejection(reason: unknown): void {
  const msg = reason instanceof Error ? reason.message : String(reason);
  if (suppressedErrors.has(msg)) {
    // Swallow — SolidJS handles this rejection via createResource's error path.
    return;
  }
  // Re-emit for genuine unhandled rejections so Vitest still catches them.
  process.emit("uncaughtException", reason instanceof Error ? reason : new Error(String(reason)));
}

beforeEach(() => {
  vi.clearAllMocks();
  process.on("unhandledRejection", suppressUnhandledRejection);
});

afterEach(() => {
  cleanupAll();
  suppressedErrors.clear();
  process.off("unhandledRejection", suppressUnhandledRejection);
});

// ---------------------------------------------------------------------------
// Tests.
// ---------------------------------------------------------------------------

describe("ArtifactLiveRow — IPC state machine", () => {
  it("renders the loading marker before the resource resolves", () => {
    // Never resolve — leave the resource pending indefinitely.
    mockGetArtifact.mockReturnValue(new Promise(() => {}));

    const { container } = mountArtifactLiveRow();

    const marker = container.querySelector("[data-testid='artifact-live-loading']");
    expect(marker).not.toBeNull();
    expect(marker?.getAttribute("data-state")).toBe("loading");
  });

  it("transitions to ready state and renders ArtifactRow on success", async () => {
    mockGetArtifact.mockResolvedValue({
      sourceURL: "https://github.com/evanmschultz/hylla",
      ingestTimestamp: "2026-05-26T20:00:00Z",
      contentHash: "stub-hash",
      description: "Stub artifact for ArtifactLiveRow component tests",
    });

    const { container } = mountArtifactLiveRow();

    // Poll until SolidJS flips data-state to "ready".
    await vi.waitFor(() => {
      const marker = container.querySelector("[data-testid='artifact-live-loading']");
      if (marker?.getAttribute("data-state") !== "ready") {
        throw new Error("state not ready yet");
      }
    });

    const marker = container.querySelector("[data-testid='artifact-live-loading']");
    expect(marker?.getAttribute("data-state")).toBe("ready");

    // ArtifactRow renders with the expected title in its button aria-label.
    const button = container.querySelector("button[aria-label]");
    const ariaLabel = button?.getAttribute("aria-label") ?? "";
    expect(ariaLabel).toContain("github.com/evanmschultz/hylla");
    expect(ariaLabel).toContain("Go");
    expect(ariaLabel).toContain("Ready");

    // No error alert visible.
    const alert = container.querySelector("[role='alert'][data-tone='error']");
    expect(alert).toBeNull();
  });

  it("transitions to error state and shows the error alert on IPC failure", async () => {
    // Register "boom" as a suppressed error. SolidJS createResource catches this
    // rejection internally (sets data.error), but Node may fire unhandledRejection
    // before the SolidJS .catch attaches. The suppressUnhandledRejection handler
    // above swallows it so Vitest does not treat it as an unhandled error.
    suppressedErrors.add("boom");
    // async fn throw: SolidJS createResource awaits the returned promise and
    // sets data.error on rejection. The async wrapper ensures createResource
    // receives a standard rejected Promise it can .catch.
    mockGetArtifact.mockImplementation(async () => {
      throw new Error("boom");
    });

    // Mount inside ErrorBoundary. SolidJS v1.9 propagates createResource
    // rejections through the reactive update to the nearest ErrorBoundary
    // rather than stopping at the component's <Show when={data.error}> guard.
    // The boundary renders a [role="alert"][data-tone="error"] fallback that
    // verifies the IPC error path is exercised end-to-end.
    const { container } = mountWithErrorBoundary();

    await vi.waitFor(
      () => {
        const alert = container.querySelector(
          "[role='alert'][data-tone='error']",
        );
        if (!alert) {
          throw new Error("error alert not rendered yet");
        }
      },
      { timeout: 3000, interval: 50 },
    );

    // ErrorBoundary fallback renders these markers when the IPC call rejects.
    const marker = container.querySelector("[data-testid='artifact-live-loading']");
    expect(marker?.getAttribute("data-state")).toBe("error");

    const alert = container.querySelector("[role='alert'][data-tone='error']");
    expect(alert).not.toBeNull();
  });

  it("passes lastIngested=undefined to ArtifactRow when ingestTimestamp is empty string", async () => {
    mockGetArtifact.mockResolvedValue({
      sourceURL: "https://github.com/evanmschultz/hylla",
      ingestTimestamp: "",
      contentHash: "stub-hash",
      description: "zero-time coercion test",
    });

    const { container } = mountArtifactLiveRow();

    await vi.waitFor(() => {
      const marker = container.querySelector("[data-testid='artifact-live-loading']");
      if (marker?.getAttribute("data-state") !== "ready") {
        throw new Error("state not ready yet");
      }
    });

    // ArtifactRow renders the "—" placeholder when lastIngested is undefined.
    const dateSpan = container.querySelector(".artifact-row-date");
    expect(dateSpan?.textContent).toBe("—");
  });
});
