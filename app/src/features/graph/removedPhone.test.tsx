// @vitest-environment jsdom

import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

// The desktop at Tauri's IPC, answering before any module loads: a phone the
// computer removed reaches nothing, so every read comes back empty.
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC(() => null, { shouldMockEvents: true });
});

import { setLinkRemoved } from "@/lib/remote/linkStatus";
import GraphPage from "./GraphPage";

// jsdom has no IntersectionObserver; the picker only watches whether its list
// is scrolled, which nothing here asks.
vi.stubGlobal(
  "IntersectionObserver",
  class {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  },
);

afterEach(() => {
  cleanup();
  setLinkRemoved(false);
});

/**
 * The ruling: on a phone the computer removed, every surface names its effect
 * and only the band says why. "Graph unavailable / Can't reach the computer"
 * gave a cause, and the ingest form floated over the box with an action that
 * could only fail.
 */
describe("the graph on a phone the computer removed", () => {
  it("says only that the graph is off, with no ingest form over it", async () => {
    render(<GraphPage />);
    // Control: before the removal the ingest form is there.
    const before =
      (await screen.findAllByRole("button", { name: /^Ingest$/ })).length > 0;

    act(() => setLinkRemoved(true));
    expect({
      before,
      off: screen.queryByText("Graph is off.") !== null,
      alerts: screen.queryAllByRole("alert").length,
      ingest: screen.queryAllByRole("button", { name: /^Ingest$/ }).length,
      path: screen.queryByPlaceholderText("/path/to/repo"),
      cause: /removed|pair again|reach|unavailable|blocked/i.test(
        document.body.textContent ?? "",
      ),
    }).toEqual({
      before: true,
      off: true,
      alerts: 0,
      ingest: 0,
      path: null,
      cause: false,
    });
  });
});
