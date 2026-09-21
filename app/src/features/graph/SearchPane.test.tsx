// @vitest-environment jsdom

/**
 * Locks the FAILURE COPY the search pane renders.
 *
 * `useSearch` stopped emitting one string and started emitting four fields, and
 * a pane that silently dropped `next` — the only line telling the reader what to
 * DO — would still pass every wire-level suite. Asserted through
 * `[data-tone="error"]` / `[role="alert"]`, never console output (HYLLA.md §9),
 * and on the RENDERED TEXT, because that is what the person typing sees.
 */

import { type HyllaClient, HyllaClientError } from "@/lib/hylla";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { SearchPane } from "./SearchPane";
import { SEARCH_DEBOUNCE_MS } from "./useSearch";

// React only honours `act` when the environment declares itself a test one;
// without this every state flush warns and the assertions read stale DOM.
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const failure = vi.hoisted(() => ({ err: null as unknown }));

vi.mock("@/lib/hylla", async (importOriginal) => {
  const original = await importOriginal<typeof import("@/lib/hylla")>();
  return {
    ...original,
    createHyllaClient: (): HyllaClient =>
      ({
        search: vi.fn(async () => {
          throw failure.err;
        }),
      }) as unknown as HyllaClient,
  };
});

/** Types a query and lets the runner's debounce plus its rejection settle. */
async function searchFor(text: string): Promise<HTMLElement> {
  render(<SearchPane focusNode={() => true} />);
  await act(async () => {
    fireEvent.change(screen.getByLabelText("Search query"), {
      target: { value: text },
    });
  });
  await act(async () => {
    await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 10);
  });
  return screen.getByTestId("search-error");
}

describe("SearchPane failure copy", () => {
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it("renders title, cause and action, with the wire text behind a disclosure", async () => {
    vi.useFakeTimers();
    failure.err = new HyllaClientError("tauri", "invoke hylla_search failed");

    const alert = await searchFor("SearchRunner");

    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Search did not run");
    expect(alert.textContent).toContain("could not reach its own backend");
    expect(alert.textContent).toContain("Restart Hylla");
    // Jargon is kept, but never first: it lives inside the disclosure.
    const detail = screen.getByTestId("search-error-detail");
    expect(detail.textContent).toBe("invoke hylla_search failed");
    expect(detail.closest("details")).not.toBeNull();
  });

  it("names the unreachable backend rather than the transport verb", async () => {
    vi.useFakeTimers();
    failure.err = new HyllaClientError("network", "request to /search failed");

    const alert = await searchFor("anything");

    expect(alert.textContent).toContain("Can't reach Hylla");
    expect(alert.textContent).toContain("Check it is running");
  });
});
