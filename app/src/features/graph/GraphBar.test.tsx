// @vitest-environment jsdom

/**
 * The graph's frame by band: what the bar holds on the phone, that a band
 * change keeps the search box as it was, and where focus goes when a box
 * closes.
 */

import type { SearchHit } from "@/lib/hylla";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { useEffect } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { barButtonName, GraphShell } from "./GraphBar";
import { graphLayoutFor, InHost, useGraphBar } from "./graphLayout";
import { SearchPane } from "./SearchPane";
import { useGraphStore } from "./store";
import { SEARCH_DEBOUNCE_MS } from "./useSearch";

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const PHONE = graphLayoutFor(375, 667);
const NARROW = graphLayoutFor(514, 700);
const WIDE = graphLayoutFor(1280, 800);

const HIT: SearchHit = {
  id: "repo@main/src/lib.rs/handler",
  name: "handler",
  kind: "code.function_item",
  language: null,
} as SearchHit;

afterEach(() => {
  cleanup();
  clearMocks();
  vi.useRealTimers();
});

/** A box drawn into the frame's host for `legend`, with a control in it. */
function LegendBox(): React.ReactElement {
  return (
    <InHost part="legend">
      <div id="graph-box-legend">
        <button type="button">inside the legend</button>
      </div>
    </InHost>
  );
}

describe("the phone's bar", () => {
  it("puts the search field alone in row one, the kind filter and the box buttons in row two, and nothing over the canvas", () => {
    render(
      <GraphShell layout={PHONE}>
        <InHost part="search">
          <SearchPane focusNode={() => true} inBar />
        </InHost>
        <LegendBox />
      </GraphShell>,
    );
    const bar = screen.getByTestId("graph-bar");
    expect(bar.dataset.rows).toBe("2");
    const searchRow = screen.getByTestId("graph-bar-search");
    expect(searchRow.className.split(/\s+/)).toContain("basis-full");
    expect(searchRow.contains(screen.getByLabelText("Search query"))).toBe(
      true,
    );
    expect(searchRow.contains(screen.getByTestId("search-kind"))).toBe(false);
    expect(bar.contains(screen.getByTestId("search-kind"))).toBe(true);
    expect(
      within(bar).getByRole("toolbar", { name: "Graph boxes" }),
    ).toBeTruthy();
    // Every box is closed until a person opens one.
    const legend = document.getElementById("graph-box-legend");
    expect(legend?.closest(".hidden")).not.toBeNull();
    fireEvent.click(screen.getByTestId("graph-bar-legend"));
    expect(legend?.closest(".hidden")).toBeNull();
  });

  it("is the narrow band's bar in one row", () => {
    render(<GraphShell layout={NARROW}>{null}</GraphShell>);
    expect(screen.getByTestId("graph-bar").dataset.rows).toBe("1");
  });

  it("is no bar in the wide band: the boxes stack in one docked column", () => {
    render(
      <GraphShell layout={WIDE}>
        <LegendBox />
      </GraphShell>,
    );
    expect(screen.queryByTestId("graph-bar")).toBeNull();
    const dock = screen.getByRole("complementary", { name: "Graph tools" });
    expect(dock.contains(document.getElementById("graph-box-legend"))).toBe(
      true,
    );
    expect(dock.className).toMatch(/w-\[18rem\]/);
    expect(dock.className.split(/\s+/)).toContain("overflow-y-auto");
  });
});

describe("a band change", () => {
  it("keeps the search box: its text, its open list and its kind filter", async () => {
    vi.useFakeTimers();
    mockWindows("main");
    mockIPC((cmd) => {
      if (cmd !== "hylla_search") throw `the test's desktop has no ${cmd}`;
      return { items: [HIT], next_cursor: null, truncated: false };
    });
    useGraphStore.setState({ scope: "Corpus", view: null });
    const tree = (layout: typeof WIDE) => (
      <GraphShell layout={layout}>
        <InHost part="search">
          <SearchPane focusNode={() => true} inBar />
        </InHost>
      </GraphShell>
    );
    const { rerender } = render(tree(NARROW));
    const input = screen.getByLabelText("Search query") as HTMLInputElement;
    await act(async () => {
      fireEvent.change(input, { target: { value: "handler" } });
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 10);
    });
    const kind = screen.getByTestId("search-kind") as HTMLSelectElement;
    await act(async () => {
      fireEvent.change(kind, { target: { value: HIT.kind } });
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 10);
    });
    expect(screen.getAllByTestId("search-hit")).toHaveLength(1);

    for (const layout of [PHONE, WIDE, NARROW]) {
      rerender(tree(layout));
      // The same element, not a new one with the old text copied in.
      expect(screen.getByLabelText("Search query")).toBe(input);
      expect(input.value).toBe("handler");
      expect(
        (screen.getByTestId("search-kind") as HTMLSelectElement).value,
      ).toBe(HIT.kind);
      expect(screen.getAllByTestId("search-hit")).toHaveLength(1);
    }
  });
});

describe("focus when a box closes", () => {
  it("goes back to the box's button when Escape closes it", () => {
    render(
      <GraphShell layout={NARROW}>
        <LegendBox />
      </GraphShell>,
    );
    const button = screen.getByTestId("graph-bar-legend");
    fireEvent.click(button);
    const inside = screen.getByRole("button", { name: "inside the legend" });
    inside.focus();
    expect(document.activeElement).toBe(inside);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(button);
  });

  it("stays on the box's button when the button closes it", () => {
    render(
      <GraphShell layout={PHONE}>
        <LegendBox />
      </GraphShell>,
    );
    const button = screen.getByTestId("graph-bar-legend");
    button.focus();
    fireEvent.click(button);
    fireEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(button);
  });
});

describe("a running ingest on the bar", () => {
  /** Reports a run the way the ingest box does. */
  function Running({ run }: { run: string | null }): null {
    const { setIngestRun } = useGraphBar();
    useEffect(() => setIngestRun(run), [run, setIngestRun]);
    return null;
  }

  it("names the run on the Ingest button and marks it, while the box is closed", () => {
    render(
      <GraphShell layout={PHONE}>
        <Running run="running, 40 seconds so far" />
      </GraphShell>,
    );
    const button = screen.getByTestId("graph-bar-ingest");
    expect(button.getAttribute("aria-label")).toBe(
      "Ingest a repository: running, 40 seconds so far",
    );
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(screen.getByTestId("graph-bar-ingest-running")).toBeTruthy();
  });

  it("is the plain name with no run", () => {
    expect(barButtonName("ingest", null)).toBe("Ingest a repository");
    expect(barButtonName("legend", "running, 1 second so far")).toBe(
      "Colour legend",
    );
  });
});
