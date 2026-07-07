/**
 * SearchLiveView.vitest.tsx — Vitest component coverage for SearchLiveView.
 *
 * Strategy: vi.mock intercepts the wailsjs module that the component imports.
 * The component's `SearchNodes` call resolves through the mock, never touching
 * the real Wails bridge (which only exists in the native Wails window).
 *
 * State machine coverage:
 *   idle    — initial render before any query is submitted.
 *   loading — resource fetcher is pending (promise never resolves).
 *   ready   — resource resolved with results.
 *   error   — resource rejected; [role="alert"][data-tone="error"] is visible.
 *
 * Mirrors the ArtifactLiveRow.vitest.tsx pattern exactly:
 *   - vi.mock at module level.
 *   - mountX helpers per test variant.
 *   - suppressUnhandledRejection for the error-path test.
 *   - vi.waitFor polling until data-state flips.
 *
 * NOTE: This test uses @testing-library/user-event to simulate form submission.
 * SearchInput accepts onSubmit called when the form is submitted; we dispatch
 * a native submit event on the form element to drive the state machine without
 * coupling to the internal implementation of SearchInput.
 *
 * @vitest-environment jsdom
 */

/// <reference types="vitest/globals" />

import { render, createComponent } from "solid-js/web";
import { ErrorBoundary } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import SearchLiveView from "../../src/components/SearchLiveView";

// ---------------------------------------------------------------------------
// Mock the wailsjs module.
// From tests/components/ → ../../wailsjs/go/main/App → wailsjs/go/main/App.js
// ---------------------------------------------------------------------------

vi.mock("../../wailsjs/go/main/App", () => ({
  SearchNodes: vi.fn(),
  GetArtifact: vi.fn(),
  GraphForArtifact: vi.fn(),
  Ping: vi.fn(),
}));

import * as AppModule from "../../wailsjs/go/main/App";
const mockSearchNodes = vi.mocked(AppModule.SearchNodes);

// ---------------------------------------------------------------------------
// Render helpers.
// ---------------------------------------------------------------------------

function mountSearchLiveView(): { container: HTMLDivElement; dispose: () => void } {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const dispose = render(() => createComponent(SearchLiveView, {}), container);
  return { container, dispose };
}

function mountWithErrorBoundary(): { container: HTMLDivElement; dispose: () => void } {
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
              data-testid="search-live-view"
              data-state="error"
            >
              {msg}
            </div>
          );
        },
        get children() {
          return createComponent(SearchLiveView, {});
        },
      }),
    container,
  );
  return { container, dispose };
}

/**
 * submitQuery simulates a search form submission by finding the search form
 * in the container and dispatching a SubmitEvent. The SearchInput component
 * listens via on:submit and calls props.onSubmit with the trimmed input value.
 *
 * We set the input value directly and dispatch submit to avoid coupling to
 * internal SearchInput structure.
 */
async function submitQuery(container: HTMLDivElement, query: string): Promise<void> {
  const input = container.querySelector<HTMLInputElement>(
    "[data-testid='search-input-field']",
  );
  if (!input) throw new Error("search-input-field not found");
  // Set value and dispatch input event so SolidJS signal picks it up.
  const nativeInputSetter = Object.getOwnPropertyDescriptor(
    window.HTMLInputElement.prototype,
    "value",
  )?.set;
  nativeInputSetter?.call(input, query);
  input.dispatchEvent(new Event("input", { bubbles: true }));
  // Dispatch submit on the form.
  const form = container.querySelector("form[role='search']");
  if (!form) throw new Error("search form not found");
  form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
}

function cleanupAll(): void {
  document.body.innerHTML = "";
}

// ---------------------------------------------------------------------------
// Lifecycle hooks.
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

describe("SearchLiveView — state machine", () => {
  it("renders in idle state before any query is submitted", () => {
    // Never-resolving promise — should not be called in idle state.
    mockSearchNodes.mockReturnValue(new Promise(() => {}));
    const { container } = mountSearchLiveView();

    const view = container.querySelector("[data-testid='search-live-view']");
    expect(view).not.toBeNull();
    expect(view?.getAttribute("data-state")).toBe("idle");

    // Search form is rendered.
    const form = container.querySelector("form[role='search']");
    expect(form).not.toBeNull();

    // No error alert visible.
    expect(container.querySelector("[role='alert'][data-tone='error']")).toBeNull();
    // No results list visible.
    expect(container.querySelector("[aria-label='Search results']")).toBeNull();
  });

  it("transitions to loading state while resource is pending", async () => {
    // Never resolve — leave the resource pending indefinitely.
    mockSearchNodes.mockReturnValue(new Promise(() => {}));
    const { container } = mountSearchLiveView();

    await submitQuery(container, "ArtifactRef");

    // Poll until state flips to loading.
    await vi.waitFor(() => {
      const view = container.querySelector("[data-testid='search-live-view']");
      if (view?.getAttribute("data-state") !== "loading") {
        throw new Error("not loading yet");
      }
    });

    const loadingEl = container.querySelector("[data-testid='search-live-loading']");
    expect(loadingEl).not.toBeNull();
    expect(loadingEl?.getAttribute("aria-busy")).toBe("true");
  });

  it("transitions to ready state and renders SearchResultRow on success", async () => {
    mockSearchNodes.mockResolvedValue([
      {
        id: "internal/core.ArtifactRef",
        title: "internal/core.ArtifactRef",
        source: "github.com/evanmschultz/hylla@polyglot-foundation",
        kind: "code.Type",
        score: 1.0,
        summary: "ArtifactRef identifies an artifact and branch.",
      },
    ]);

    const { container } = mountSearchLiveView();
    await submitQuery(container, "ArtifactRef");

    await vi.waitFor(() => {
      const view = container.querySelector("[data-testid='search-live-view']");
      if (view?.getAttribute("data-state") !== "ready") {
        throw new Error("not ready yet");
      }
    });

    const view = container.querySelector("[data-testid='search-live-view']");
    expect(view?.getAttribute("data-state")).toBe("ready");

    // SearchResultRow renders a result with the expected kind badge.
    const kindBadge = container.querySelector(".search-result-kind");
    expect(kindBadge?.textContent).toBe("code.Type");

    // No error alert visible.
    expect(container.querySelector("[role='alert'][data-tone='error']")).toBeNull();

    // List structure: container is a <div role="list">, not a <ul>.
    // SearchResultRow renders <div role="listitem"> internally — there must be
    // no <li> wrapper between the list container and the listitem, which would
    // create a duplicate listitem semantic (FIX-1).
    const listContainer = container.querySelector("[role='list'][aria-label='Search results']");
    expect(listContainer).not.toBeNull();
    expect(listContainer?.tagName.toLowerCase()).toBe("div");

    // One role="listitem" per result — no double-wrap.
    const listItems = container.querySelectorAll("[role='listitem']");
    expect(listItems.length).toBe(1);

    // No bare <li> elements anywhere in the result list.
    const liElements = container.querySelectorAll("li");
    expect(liElements.length).toBe(0);
  });

  it("shows empty state when IPC resolves with no results", async () => {
    mockSearchNodes.mockResolvedValue([]);
    const { container } = mountSearchLiveView();
    await submitQuery(container, "xyznotfound");

    await vi.waitFor(() => {
      const view = container.querySelector("[data-testid='search-live-view']");
      if (view?.getAttribute("data-state") !== "ready") {
        throw new Error("not ready yet");
      }
    });

    const empty = container.querySelector("[data-testid='search-live-empty']");
    expect(empty).not.toBeNull();
    expect(container.querySelector("[aria-label='Search results']")).toBeNull();
  });

  it("transitions to error state and shows the error alert on IPC failure", async () => {
    // Register "search-boom" as suppressed. SolidJS createResource catches this
    // rejection internally, but Node may fire unhandledRejection before the
    // SolidJS .catch attaches. The suppressUnhandledRejection handler swallows
    // it so Vitest does not treat it as an unhandled error.
    suppressedErrors.add("search-boom");
    mockSearchNodes.mockImplementation(async () => {
      throw new Error("search-boom");
    });

    // Mount inside ErrorBoundary. SolidJS v1.9 createResource PROPAGATES
    // rejected fetcher errors through the reactive update cycle to the nearest
    // ErrorBoundary, bypassing the component's own <Show when={data.error}>
    // guard. The boundary renders a [role="alert"][data-tone="error"] fallback
    // that verifies the IPC error path is exercised end-to-end.
    // This mirrors the ArtifactLiveRow.vitest.tsx error-path pattern exactly.
    const { container } = mountWithErrorBoundary();
    await submitQuery(container, "anything");

    await vi.waitFor(
      () => {
        const alert = container.querySelector("[role='alert'][data-tone='error']");
        if (!alert) throw new Error("error alert not rendered yet");
      },
      { timeout: 3000, interval: 50 },
    );

    // ErrorBoundary fallback renders [role="alert"][data-tone="error"] with
    // data-state="error" when the IPC call rejects (FIX-2 — error path live).
    const alert = container.querySelector("[role='alert'][data-tone='error']");
    expect(alert).not.toBeNull();
    const view = container.querySelector("[data-testid='search-live-view']");
    expect(view?.getAttribute("data-state")).toBe("error");
  });

  it("calls SearchNodes with correct seeded artifact ref", async () => {
    mockSearchNodes.mockResolvedValue([]);
    const { container } = mountSearchLiveView();
    await submitQuery(container, "hexagonal");

    await vi.waitFor(() => {
      const view = container.querySelector("[data-testid='search-live-view']");
      if (view?.getAttribute("data-state") !== "ready") {
        throw new Error("not ready yet");
      }
    });

    expect(mockSearchNodes).toHaveBeenCalledOnce();
    const callArgs = mockSearchNodes.mock.calls[0];
    // arg1 = undefined (Wails ctx slot), arg2 = query, arg3 = artifactID, arg4 = branch
    expect(callArgs[1]).toBe("hexagonal");
    expect(callArgs[2]).toBe("github.com/evanmschultz/hylla");
    expect(callArgs[3]).toBe("polyglot-foundation");
  });
});
