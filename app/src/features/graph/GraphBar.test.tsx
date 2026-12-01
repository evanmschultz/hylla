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
  waitFor,
  within,
} from "@testing-library/react";
import { StrictMode, useEffect, useRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  barButtonName,
  GraphShell,
  NOT_DRAWN,
  NOT_DRAWN_CLASS,
  SAID_MS,
  UPDATING,
} from "./GraphBar";
import {
  createGraphHosts,
  GraphHostsProvider,
  graphLayoutFor,
  HostSlot,
  InHost,
  useContainerLayout,
  useGraphBar,
  useGraphDrawn,
  useGraphPresent,
} from "./graphLayout";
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
  useGraphDrawn(true);
  return null;
}

/** Says there is no graph, the way the graph's body does with no view. */
function Gone(): null {
  useGraphPresent(false);
  return null;
}

/** A box drawn into the frame's host for `legend`, with a control in it, as
 * the drawn graph fills it; `drawn` false is the graph empty or loading. */
function LegendBox({ drawn = true }: { drawn?: boolean }): React.ReactElement {
  return (
    <>
      {drawn ? <Drawn /> : <Gone />}
      <InHost part="legend">
        <div id="graph-box-legend">
          <button type="button">inside the legend</button>
        </div>
      </InHost>
    </>
  );
}

/** The canvas: it fills the status box while it is mounted. */
function Canvas(): React.ReactElement {
  useGraphDrawn(true);
  return (
    <InHost part="status">
      <div id="graph-box-status">
        <button type="button" data-testid="status-inside">
          inside the status
        </button>
        <button type="button">no id</button>
      </div>
    </InHost>
  );
}

/** The line a box the graph fills shows while the graph is rebuilt. */
function updatingLine(box: string): HTMLElement | null {
  return document.querySelector<HTMLElement>(
    `[data-testid="graph-box-updating"][data-box="${box}"]`,
  );
}

/** The ingest box: always filled, never emptied by a rebuild. */
function IngestBox(): React.ReactElement {
  return (
    <InHost part="ingest">
      <div id="graph-box-ingest">
        <input aria-label="Path" />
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

  it("say why in sight, never by a tooltip", () => {
    render(tree(false));
    const reason = screen.getByTestId("graph-bar-not-drawn");
    expect(reason.textContent).toBe(
      "Nothing to show until the graph is drawn.",
    );
    expect(reason.className.split(/\s+/)).not.toContain("sr-only");
    for (const button of screen
      .getByRole("toolbar", { name: "Graph boxes" })
      .querySelectorAll("button"))
      expect(button.hasAttribute("title"), button.dataset.testid).toBe(false);
  });

  it("open once the graph is drawn, stay open while it goes, and show again when it is back", () => {
    const { rerender } = render(tree(true));
    const button = screen.getByTestId("graph-bar-legend");
    expect(button.hasAttribute("aria-disabled")).toBe(false);
    expect(button.getAttribute("aria-controls")).toBe("graph-box-legend");
    expect(screen.getByTestId("graph-bar-not-drawn").textContent).toBe("");
    fireEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("true");
    rerender(tree(false));
    // Not shown with no graph to fill it.
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(
      document.getElementById("graph-box-legend")?.closest(".hidden"),
    ).not.toBeNull();
    // Still open: back again, it shows with no click.
    rerender(tree(true));
    expect(button.getAttribute("aria-expanded")).toBe("true");
    expect(
      document.getElementById("graph-box-legend")?.closest(".hidden"),
    ).toBeNull();
  });
});

describe("a box open while the graph is rebuilt", () => {
  /** The frame with the canvas of build `build`, none while it builds, or
   * no graph at all ("gone"); `ingest` adds the ingest box. */
  const tree = (
    layout: typeof WIDE,
    build: number | null | "gone",
    ingest = false,
  ) => (
    <GraphShell layout={layout}>
      {build === "gone" ? <Gone /> : build !== null && <Canvas key={build} />}
      {ingest && <IngestBox />}
    </GraphShell>
  );

  for (const layout of [NARROW, PHONE]) {
    it(`stays open across ten rebuilds, with focus kept (${layout.band})`, () => {
      const { rerender } = render(tree(layout, 0));
      const button = screen.getByTestId("graph-bar-status");
      fireEvent.click(button);
      screen.getByRole("button", { name: "inside the status" }).focus();
      for (let build = 1; build <= 10; build += 1) {
        // A poll found a newer view: the canvas goes while it is rebuilt.
        rerender(tree(layout, null));
        expect(button.getAttribute("aria-expanded"), `gone ${build}`).toBe(
          "true",
        );
        expect(updatingLine("status")?.textContent, `updating ${build}`).toBe(
          UPDATING,
        );
        rerender(tree(layout, build));
        expect(button.getAttribute("aria-expanded"), `back ${build}`).toBe(
          "true",
        );
        expect(
          document.getElementById("graph-box-status")?.closest(".hidden"),
          `shown ${build}`,
        ).toBeNull();
        expect(document.activeElement, `focus ${build}`).toBe(
          screen.getByRole("button", { name: "inside the status" }),
        );
      }
    });
  }

  it("leaves focus the person moved elsewhere where it is", () => {
    const { rerender } = render(tree(NARROW, 0));
    const button = screen.getByTestId("graph-bar-status");
    fireEvent.click(button);
    screen.getByRole("button", { name: "inside the status" }).focus();
    rerender(tree(NARROW, null));
    button.focus();
    rerender(tree(NARROW, 1));
    expect(document.activeElement).toBe(button);
  });

  it("says it is updating in the open box, so its button is true to the screen", () => {
    const { rerender } = render(tree(NARROW, 0));
    const button = screen.getByTestId("graph-bar-status");
    fireEvent.click(button);
    rerender(tree(NARROW, null));
    expect(button.hasAttribute("aria-disabled")).toBe(false);
    expect(button.getAttribute("aria-expanded")).toBe("true");
    const controlled = document.getElementById(
      button.getAttribute("aria-controls") ?? "",
    );
    expect(controlled?.textContent).toBe(UPDATING);
    expect(controlled?.getAttribute("role")).toBe("status");
    expect(controlled?.closest(".hidden")).toBeNull();
    // No reason line: the button works.
    expect(screen.getByTestId("graph-bar-not-drawn").textContent).toBe("");
    rerender(tree(NARROW, 1));
    expect(updatingLine("status")).toBeNull();
    expect(document.getElementById("graph-box-status")?.textContent).toContain(
      "inside the status",
    );
  });

  it("opens a closed box while the graph is rebuilt, and it says it is updating", () => {
    const { rerender } = render(tree(PHONE, 0));
    rerender(tree(PHONE, null));
    const button = screen.getByTestId("graph-bar-status");
    fireEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("true");
    expect(document.getElementById("graph-box-status")?.textContent).toBe(
      UPDATING,
    );
  });

  it("closes the updating box on Escape, with focus on its button", () => {
    const { rerender } = render(tree(NARROW, 0));
    const button = screen.getByTestId("graph-bar-status");
    fireEvent.click(button);
    rerender(tree(NARROW, null));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(button);
    // Closed for good: the rebuilt graph does not open it again.
    rerender(tree(NARROW, 1));
    expect(button.getAttribute("aria-expanded")).toBe("false");
  });

  it("closes the updating box on a press outside it, never on one inside it", () => {
    const { rerender } = render(tree(NARROW, 0));
    const button = screen.getByTestId("graph-bar-status");
    fireEvent.click(button);
    rerender(tree(NARROW, null));
    fireEvent.pointerDown(updatingLine("status") as HTMLElement);
    expect(button.getAttribute("aria-expanded")).toBe("true");
    fireEvent.pointerDown(screen.getByTestId("graph-frame"));
    expect(button.getAttribute("aria-expanded")).toBe("false");
  });

  it("gives focus to the box's button when no element in the rebuilt box has the same id or test id", () => {
    const { rerender } = render(tree(NARROW, 0));
    const button = screen.getByTestId("graph-bar-status");
    fireEvent.click(button);
    screen.getByRole("button", { name: "no id" }).focus();
    rerender(tree(NARROW, null));
    rerender(tree(NARROW, 1));
    expect(document.activeElement).toBe(button);
  });

  it("owes no focus once the person presses anywhere during the rebuild", () => {
    const { rerender } = render(tree(NARROW, 0));
    fireEvent.click(screen.getByTestId("graph-bar-status"));
    screen.getByRole("button", { name: "inside the status" }).focus();
    rerender(tree(NARROW, null));
    // A press inside the box: it stays open, and focus stays on the page.
    fireEvent.pointerDown(updatingLine("status") as HTMLElement);
    rerender(tree(NARROW, 1));
    expect(document.activeElement).toBe(document.body);
  });

  it("owes no focus once focus has gone anywhere during the rebuild", () => {
    const { rerender } = render(tree(NARROW, 0));
    const button = screen.getByTestId("graph-bar-status");
    fireEvent.click(button);
    screen.getByRole("button", { name: "inside the status" }).focus();
    rerender(tree(NARROW, null));
    button.focus();
    button.blur();
    rerender(tree(NARROW, 1));
    expect(document.activeElement).toBe(document.body);
  });

  it("owes no focus once the graph is gone", () => {
    const { rerender } = render(tree(NARROW, 0));
    fireEvent.click(screen.getByTestId("graph-bar-status"));
    screen.getByRole("button", { name: "inside the status" }).focus();
    rerender(tree(NARROW, "gone"));
    rerender(tree(NARROW, 1));
    expect(document.activeElement).toBe(document.body);
  });

  it("holds no focus for a box a rebuild does not empty", () => {
    const { rerender } = render(tree(WIDE, 0, true));
    const field = screen.getByLabelText("Path") as HTMLInputElement;
    field.focus();
    rerender(tree(WIDE, null, true));
    // Focus leaves the field with no focus event anywhere else.
    field.blur();
    rerender(tree(WIDE, 1, true));
    expect(document.activeElement).toBe(document.body);
  });
});

describe("a box's three states", () => {
  const tree = (build: number | null | "gone") => (
    <GraphShell layout={NARROW}>
      {build === "gone" ? <Gone /> : build !== null && <Canvas key={build} />}
    </GraphShell>
  );

  /** What the status button and its box say now. */
  function seen() {
    const button = screen.getByTestId("graph-bar-status");
    const controls = button.getAttribute("aria-controls");
    const box = controls === null ? null : document.getElementById(controls);
    return {
      disabled: button.getAttribute("aria-disabled") === "true",
      expanded: button.getAttribute("aria-expanded"),
      boxShown: box !== null && box.closest(".hidden") === null,
      updating: updatingLine("status") !== null,
      reason: screen.getByTestId("graph-bar-not-drawn").textContent,
    };
  }

  it("goes absent, filled, rebuilding, filled and absent, true to the screen in each", () => {
    const { rerender } = render(tree("gone"));
    const absent = {
      disabled: true,
      expanded: "false",
      boxShown: false,
      updating: false,
      reason: NOT_DRAWN,
    };
    expect(seen(), "absent").toEqual(absent);
    rerender(tree(0));
    fireEvent.click(screen.getByTestId("graph-bar-status"));
    const filled = {
      disabled: false,
      expanded: "true",
      boxShown: true,
      updating: false,
      reason: "",
    };
    expect(seen(), "filled").toEqual(filled);
    rerender(tree(null));
    expect(seen(), "rebuilding").toEqual({ ...filled, updating: true });
    rerender(tree(1));
    expect(seen(), "filled again").toEqual(filled);
    rerender(tree("gone"));
    expect(seen(), "absent again").toEqual(absent);
  });

  it("keeps the reason's place, one line high, in every state, so the bar never changes height", () => {
    const { rerender } = render(tree("gone"));
    for (const build of ["gone", 0, null, 1, "gone"] as const) {
      rerender(tree(build));
      const reason = screen.getByTestId("graph-bar-not-drawn");
      expect(reason.className, String(build)).toBe(NOT_DRAWN_CLASS);
      expect(reason.parentElement, String(build)).toBe(
        screen.getByTestId("graph-bar"),
      );
    }
    const classes = NOT_DRAWN_CLASS.split(/\s+/);
    // A fixed height of one line, a row of its own, never wrapping to two.
    expect(classes).toEqual(
      expect.arrayContaining(["h-5", "leading-5", "basis-full", "truncate"]),
    );
    expect(NOT_DRAWN_CLASS).not.toMatch(/\d+px/);
  });

  it("in the docked column: left out while absent, updating while rebuilt", () => {
    const wide = (build: number | null | "gone") => (
      <GraphShell layout={WIDE}>
        {build === "gone" ? <Gone /> : build !== null && <Canvas key={build} />}
      </GraphShell>
    );
    const { rerender } = render(wide("gone"));
    const place = () =>
      screen
        .getByTestId("graph-dock")
        .querySelector<HTMLElement>('[data-graph-box="status"]');
    expect(place()?.className.split(/\s+/)).toContain("hidden");
    rerender(wide(0));
    expect(place()?.className.split(/\s+/)).not.toContain("hidden");
    rerender(wide(null));
    const updating = updatingLine("status");
    expect(updating?.textContent).toBe(UPDATING);
    // No box was asked for: nothing is read out on each rebuild.
    expect(updating?.hasAttribute("role")).toBe(false);
  });
});

describe("focus in a docked box as the frame narrows", () => {
  const tree = (layout: typeof WIDE, drawn: boolean) => (
    <GraphShell layout={layout}>
      <LegendBox drawn={drawn} />
    </GraphShell>
  );

  it("opens that box from the bar, so focus stays in it", () => {
    const { rerender } = render(tree(WIDE, true));
    const inside = screen.getByRole("button", { name: "inside the legend" });
    inside.focus();
    rerender(tree(NARROW, true));
    expect(
      screen.getByTestId("graph-bar-legend").getAttribute("aria-expanded"),
    ).toBe("true");
    expect(
      document.getElementById("graph-box-legend")?.closest(".hidden"),
    ).toBeNull();
    expect(document.activeElement).toBe(inside);
  });

  it("gives focus to the box's button, and says so, when the box cannot open", () => {
    const { rerender } = render(tree(WIDE, false));
    screen.getByRole("button", { name: "inside the legend" }).focus();
    rerender(tree(NARROW, false));
    expect(document.activeElement).toBe(screen.getByTestId("graph-bar-legend"));
    expect(screen.getByTestId("graph-said").textContent).toBe(
      "Colour legend is closed in the bar. Focus is on its button.",
    );
  });

  it("clears what it said, so the same words are read again next time", () => {
    vi.useFakeTimers();
    const { rerender } = render(tree(WIDE, false));
    const said = screen.getByTestId("graph-said");
    const words = "Colour legend is closed in the bar. Focus is on its button.";
    for (const round of [1, 2]) {
      rerender(tree(WIDE, false));
      screen.getByRole("button", { name: "inside the legend" }).focus();
      rerender(tree(NARROW, false));
      expect(said.textContent, `said ${round}`).toBe(words);
      act(() => {
        vi.advanceTimersByTime(SAID_MS);
      });
      expect(said.textContent, `cleared ${round}`).toBe("");
    }
  });
});

describe("a place that takes its host again", () => {
  it("owes no focus after a ref run twice, so a later move takes none", () => {
    const hosts = createGraphHosts();
    const tree = (place: string) => (
      <StrictMode>
        <GraphHostsProvider value={hosts}>
          <HostSlot key={place} part="search" />
          <InHost part="search">
            <input aria-label="Typed" />
          </InHost>
        </GraphHostsProvider>
      </StrictMode>
    );
    const { rerender } = render(tree("a"));
    const input = screen.getByLabelText("Typed") as HTMLInputElement;
    input.focus();
    // The new place's ref runs, is let go and runs again on the same element.
    rerender(tree("b"));
    expect(document.activeElement).toBe(input);
    input.blur();
    rerender(tree("c"));
    expect(document.activeElement).toBe(document.body);
  });
});

describe("the frame's band and the text size", () => {
  function Probe(): React.ReactElement {
    const ref = useRef<HTMLDivElement>(null);
    const layout = useContainerLayout(ref);
    return <div ref={ref} data-testid="probe" data-band={layout.band} />;
  }

  it("is read again when the root's text size changes", async () => {
    const rect = vi
      .spyOn(HTMLElement.prototype, "getBoundingClientRect")
      .mockReturnValue({ width: 500, height: 700 } as DOMRect);
    const root = document.documentElement;
    try {
      root.style.fontSize = "16px";
      const { unmount } = render(<Probe />);
      const probe = screen.getByTestId("probe");
      expect(probe.dataset.band).toBe("narrow");
      // 500px at 20px a rem is 25rem: the phone's band.
      await act(async () => {
        root.style.fontSize = "20px";
      });
      await waitFor(() => expect(probe.dataset.band).toBe("phone"));
      unmount();
    } finally {
      root.style.fontSize = "";
      rect.mockRestore();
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
