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

import type { SearchHit } from "@/lib/hylla";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SearchPane } from "./SearchPane";
import { SEARCH_DEBOUNCE_MS } from "./useSearch";

// React only honours `act` when the environment declares itself a test one;
// without this every state flush warns and the assertions read stale DOM.
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

/**
 * The desktop behind Hylla's own client, at the true boundary: Tauri's IPC
 * mock answers `hylla_search` with `hits`, or refuses it with `refusal`, the
 * words the desktop's command returns. The pane, its search runner and the
 * client run for real. Any other command is refused, so a pane that starts
 * asking for something new fails loud.
 */
function desktop(answer: { hits?: SearchHit[]; refusal?: string }): void {
  mockWindows("main");
  mockIPC((cmd) => {
    if (cmd !== "hylla_search") throw `the test's desktop has no ${cmd}`;
    if (answer.refusal !== undefined) throw answer.refusal;
    return { items: answer.hits ?? [], next_cursor: null, truncated: false };
  });
}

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

afterEach(() => {
  cleanup();
  clearMocks();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("SearchPane failure copy", () => {
  it("renders title, cause and action, with the wire text behind a disclosure", async () => {
    vi.useFakeTimers();
    const refusal = "the corpus database could not be opened";
    desktop({ refusal });

    const alert = await searchFor("SearchRunner");

    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    // The desktop answered, so the pane never says it could not be reached.
    expect(alert.textContent).toContain("Search was refused");
    expect(alert.textContent).toContain("refused the search");
    expect(alert.textContent).toContain("Technical detail below says why.");
    expect(alert.textContent).not.toContain("could not reach");
    expect(alert.textContent).not.toContain("Restart");
    // Jargon is kept, but never first: it lives inside the disclosure.
    const detail = screen.getByTestId("search-error-detail");
    expect(detail.textContent).toBe(refusal);
    expect(detail.closest("[hidden]")).not.toBeNull();
    fireEvent.click(within(alert).getByText("Technical detail"));
    expect(detail.closest("[hidden]")).toBeNull();
  });

  it("names the unreachable backend rather than the transport verb", async () => {
    vi.useFakeTimers();
    // No desktop: the browser build reaches Hylla over the network, and the
    // network refuses, as a stopped Hylla does.
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw new TypeError("Failed to fetch");
      }),
    );

    const alert = await searchFor("anything");

    expect(alert.textContent).toContain("Can't reach Hylla");
    expect(alert.textContent).toContain("Check it is running");
    expect(screen.getByTestId("search-error-detail").textContent).toBe(
      "request to /search failed",
    );
  });
});

describe("SearchPane hit location", () => {
  it("shows a parent whose name holds '/' whole, and never splits a hit's own name", async () => {
    vi.useFakeTimers();
    const hit = (id: string, name: string): SearchHit => ({
      id,
      name,
      kind: "code.function_definition",
      language: null,
      score: 1,
    });
    desktop({
      hits: [
        hit('local/m@main/ambient.d.ts/anonymous/"pkg%2Fsub"/helper', "helper"),
        hit("local/m@main/frac.cpp/num/Frac/operator%2F", "operator/"),
      ],
    });

    render(<SearchPane focusNode={() => true} />);
    await act(async () => {
      fireEvent.change(screen.getByLabelText("Search query"), {
        target: { value: "helper" },
      });
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 10);
    });

    const wheres = screen.getAllByTestId("search-hit-where");
    const parts = wheres.map((w) =>
      Array.from(w.children).map((c) => c.textContent),
    );
    expect(parts).toEqual([
      ["ambient.d.ts/anonymous/", '"pkg/sub"'],
      ["frac.cpp/num/", "Frac"],
    ]);
    const rows = screen.getAllByTestId("search-hit");
    expect(rows[1].getAttribute("aria-label")).toBe(
      "operator/, code.function_definition, in frac.cpp/num/Frac",
    );
  });
});
