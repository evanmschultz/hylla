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

/** Says the graph is drawn, the way the canvas does while it is mounted. */
function Drawn(): null {
  const { setDrawn } = useGraphBar();
  useEffect(() => {
    setDrawn(true);
    return () => setDrawn(false);
  }, [setDrawn]);
  return null;
}

/** A box drawn into the frame's host for `legend`, with a control in it, as
 * the drawn graph fills it; `drawn` false is the graph empty or loading. */
function LegendBox({ drawn = true }: { drawn?: boolean }): React.ReactElement {
  return (
    <>
      {drawn && <Drawn />}
      <InHost part="legend">
        <div id="graph-box-legend">
          <button type="button">inside the legend</button>
        </div>
      </InHost>
    </>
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

describe("typing across a band change", () => {
  const tree = (layout: typeof WIDE) => (
    <GraphShell layout={layout}>
      <InHost part="search">
        <input aria-label="Typed" defaultValue="handler" />
      </InHost>
      <LegendBox />
    </GraphShell>
  );

  it("keeps focus and the caret in the search field as it moves between the search row and the bar", () => {
    const { rerender } = render(tree(WIDE));
    const input = screen.getByLabelText("Typed") as HTMLInputElement;
    input.focus();
    input.setSelectionRange(2, 5, "backward");
    for (const layout of [NARROW, WIDE, PHONE, WIDE]) {
      rerender(tree(layout));
      expect(document.activeElement, layout.band).toBe(input);
      expect(
        [input.selectionStart, input.selectionEnd, input.selectionDirection],
        layout.band,
      ).toEqual([2, 5, "backward"]);
    }
  });

  it("leaves focus that was elsewhere where it was", () => {
    const { rerender } = render(tree(WIDE));
    const other = screen.getByRole("button", { name: "inside the legend" });
    other.focus();
    rerender(tree(NARROW));
    expect(document.activeElement).not.toBe(screen.getByLabelText("Typed"));
  });
});

describe("the boxes the graph fills, while it is empty or loading", () => {
  const tree = (drawn: boolean) => (
    <GraphShell layout={NARROW}>
      <LegendBox drawn={drawn} />
    </GraphShell>
  );

  it("are muted, say why, and never open empty", () => {
    render(tree(false));
    for (const box of ["concepts", "status", "legend"] as const) {
      const button = screen.getByTestId(`graph-bar-${box}`);
      expect(button.getAttribute("aria-disabled"), box).toBe("true");
      const reason = document.getElementById(
        button.getAttribute("aria-describedby") ?? "",
      );
      expect(reason?.textContent, box).toBe(
        "Nothing to show until the graph is drawn.",
      );
      expect(button.hasAttribute("aria-controls"), box).toBe(false);
      fireEvent.click(button);
      expect(button.getAttribute("aria-expanded"), box).toBe("false");
    }
    expect(
      document.getElementById("graph-box-legend")?.closest(".hidden"),
    ).not.toBeNull();
    // The picker and the ingest form need no graph.
    for (const box of ["artifacts", "ingest"] as const) {
      const button = screen.getByTestId(`graph-bar-${box}`);
      expect(button.hasAttribute("aria-disabled"), box).toBe(false);
      fireEvent.click(button);
      expect(button.getAttribute("aria-expanded"), box).toBe("true");
    }
  });

  it("open once the graph is drawn, and close when it goes", () => {
    const { rerender } = render(tree(true));
    const button = screen.getByTestId("graph-bar-legend");
    expect(button.hasAttribute("aria-disabled")).toBe(false);
    expect(button.getAttribute("aria-controls")).toBe("graph-box-legend");
    fireEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("true");
    rerender(tree(false));
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(
      document.getElementById("graph-box-legend")?.closest(".hidden"),
    ).not.toBeNull();
    // Back again, it stays closed until a person opens it.
    rerender(tree(true));
    expect(button.getAttribute("aria-expanded")).toBe("false");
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
