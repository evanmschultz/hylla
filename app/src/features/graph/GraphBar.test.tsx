// @vitest-environment jsdom

/**
 * The graph's frame by band: what the bar holds on the phone, that a band
 * change keeps the search box as it was, and where focus goes when a box
 * closes.
 */

import type { GraphView, SearchHit } from "@/lib/hylla";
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
import { ConceptPane } from "./ConceptPane";
import {
  barButtonName,
  GraphShell,
  NOT_DRAWN,
  NOT_DRAWN_CLASS,
  SAID_MS,
  sameElementIn,
  UPDATING,
} from "./GraphBar";
import { canvasTakesKey } from "./GraphCanvas";
import {
  createGraphHosts,
  GraphHostsProvider,
  graphLayoutFor,
  HostSlot,
  InHost,
  keyFromFrame,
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

describe("the boxes the graph fills while Flow is shown", () => {
  /** The frame on the map with its canvas drawn, or in Flow, which mounts
   * no canvas: the graph is still there, read for the map. */
  const tree = (layout: typeof WIDE, flow: boolean) => (
    <GraphShell layout={layout} flow={flow}>
      {!flow && <Canvas />}
    </GraphShell>
  );

  for (const layout of [NARROW, PHONE, WIDE]) {
    it(`never say they are updating: they are absent (${layout.band})`, () => {
      const { rerender } = render(tree(layout, false));
      if (layout.bar) fireEvent.click(screen.getByTestId("graph-bar-status"));
      rerender(tree(layout, true));
      for (const box of ["concepts", "status", "legend"]) {
        expect(updatingLine(box), box).toBeNull();
      }
      if (layout.bar) {
        const button = screen.getByTestId("graph-bar-status");
        expect(button.getAttribute("aria-disabled")).toBe("true");
        expect(button.getAttribute("aria-expanded")).toBe("false");
        expect(screen.getByTestId("graph-bar-not-drawn").textContent).toBe(
          NOT_DRAWN,
        );
      } else {
        const dock = screen.getByRole("complementary", { name: "Graph tools" });
        for (const box of ["concepts", "status", "legend"]) {
          const place = dock.querySelector(
            `[data-testid="graph-box-title"][data-box="${box}"]`,
          );
          expect(place?.closest(".hidden"), box).not.toBeNull();
        }
      }
      // Back on the map, the canvas fills them again.
      rerender(tree(layout, false));
      expect(updatingLine("status")).toBeNull();
      expect(
        document.getElementById("graph-box-status")?.closest(".hidden"),
      ).toBeNull();
    });
  }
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

describe("the element a rebuild gives focus back to", () => {
  /** A host holding `html`, and an element no longer in the page that
   * carried `attributes`. */
  function rebuilt(html: string, attributes: Record<string, string>) {
    const host = document.createElement("div");
    host.innerHTML = html;
    const was = document.createElement("button");
    for (const [name, value] of Object.entries(attributes))
      was.setAttribute(name, value);
    return { host, was };
  }

  it("finds it by node id, never the first of a shared test id", () => {
    const { host, was } = rebuilt(
      '<button data-testid="m" data-node-id="a"></button><button data-testid="m" data-node-id="b"></button>',
      { "data-testid": "m", "data-node-id": "b" },
    );
    expect(sameElementIn(host, was)).toBe(host.children[1]);
  });

  it("finds it by slug", () => {
    const { host, was } = rebuilt(
      '<button data-slug="one"></button><button data-slug="two"></button>',
      { "data-slug": "two" },
    );
    expect(sameElementIn(host, was)).toBe(host.children[1]);
  });

  it("takes a test id only when one element in the box has it", () => {
    const shared = rebuilt(
      '<button data-testid="m"></button><button data-testid="m"></button>',
      { "data-testid": "m" },
    );
    expect(sameElementIn(shared.host, shared.was)).toBeNull();
    const one = rebuilt('<button data-testid="m"></button>', {
      "data-testid": "m",
    });
    expect(sameElementIn(one.host, one.was)).toBe(one.host.children[0]);
  });

  it("prefers the one in sight when several share a node id", () => {
    const { host, was } = rebuilt(
      '<ul hidden><li><button data-node-id="a"></button></li></ul><ul><li><button data-node-id="a"></button></li></ul>',
      { "data-node-id": "a" },
    );
    expect(sameElementIn(host, was)).toBe(host.querySelectorAll("button")[1]);
  });
});

describe("focus a rebuild cannot give back to the same element", () => {
  /** The canvas, whose rebuilt status box holds the button `kept`, muted
   * when `off`, and another button when `other`. */
  function Flaky({ off, other }: { off: boolean; other: boolean }) {
    useGraphDrawn(true);
    return (
      <>
        <div
          role="application"
          // biome-ignore lint/a11y/noNoninteractiveTabindex: the canvas takes focus as the real one does
          tabIndex={0}
          aria-label="Graph"
        />
        <InHost part="status">
          <div id="graph-box-status">
            <button type="button" id="kept" disabled={off}>
              kept
            </button>
            {other && <button type="button">other</button>}
          </div>
        </InHost>
      </>
    );
  }
  const tree = (
    layout: typeof WIDE,
    build: number | null,
    off = false,
    other = false,
  ) => (
    <GraphShell layout={layout}>
      {build !== null && <Flaky key={build} off={off} other={other} />}
    </GraphShell>
  );
  /** Focuses `kept` in build 0 of `layout`, and rebuilds it as `off` and
   * `other` say. */
  function rebuildFrom(layout: typeof WIDE, off: boolean, other: boolean) {
    const { rerender } = render(tree(layout, 0));
    if (layout.bar) fireEvent.click(screen.getByTestId("graph-bar-status"));
    screen.getByRole("button", { name: "kept" }).focus();
    rerender(tree(layout, null));
    rerender(tree(layout, 1, off, other));
  }

  it("goes to the box's button in the bar when the same element is muted", () => {
    rebuildFrom(NARROW, true, true);
    expect(document.activeElement).toBe(screen.getByTestId("graph-bar-status"));
  });

  it("goes to the first element in sight in the box with no bar", () => {
    rebuildFrom(WIDE, true, true);
    expect(document.activeElement).toBe(
      screen.getByRole("button", { name: "other" }),
    );
  });

  it("goes to the canvas with no bar and nothing in the box to take it", () => {
    rebuildFrom(WIDE, true, false);
    expect(document.activeElement).toBe(
      screen.getByRole("application", { name: "Graph" }),
    );
  });
});

describe("focus in the concept box across a rebuild", () => {
  const ARTIFACT = "hylla-fixture/e2e-seed@main";
  const SHARED = `${ARTIFACT}/src/pricing.rs/line_cents`;
  const view = {
    nodes: [
      {
        id: SHARED,
        name: "line_cents",
        kind: "code.function_item",
        has_children: false,
        enriched: false,
      },
    ],
    edges: [],
    node_total: 1,
    edge_total: 0,
    truncated: false,
    excluded: {
      nodes: 0,
      nodes_by_kind: {},
      edges_dangling_filtered: 0,
      edges_dangling_unresolved: 0,
      edges_left_out: 0,
    },
    concept_groups: [
      {
        concept_id: "__corpus__@concepts/alpha-one",
        slug: "alpha-one",
        summary: "",
        summary_missing: false,
        members: [SHARED, `${ARTIFACT}/src/a.rs/a`],
      },
      {
        concept_id: "__corpus__@concepts/beta-two",
        slug: "beta-two",
        summary: "",
        summary_missing: false,
        members: [SHARED, `${ARTIFACT}/src/b.rs/b`],
      },
    ],
  } as GraphView;

  /** The canvas: it fills the concept box while it is mounted. */
  function ConceptCanvas(): React.ReactElement {
    useGraphDrawn(true);
    return <ConceptPane focusNode={() => true} />;
  }
  const tree = (layout: typeof WIDE, build: number | null) => (
    <GraphShell layout={layout}>
      {build !== null && <ConceptCanvas key={build} />}
    </GraphShell>
  );
  /** The row of the group `slug`. */
  const row = (slug: string): HTMLElement =>
    document.querySelector<HTMLElement>(
      `[data-testid="concept-row"][data-slug="${slug}"]`,
    ) as HTMLElement;
  const pressOf = (slug: string): HTMLElement =>
    within(row(slug)).getByRole("button");

  afterEach(() => {
    useGraphStore.setState({ view: null, selection: null });
  });

  for (const layout of [WIDE, NARROW]) {
    it(`gives it back to the same group's row (${layout.band})`, () => {
      useGraphStore.setState({ view, selection: null });
      const { rerender } = render(tree(layout, 0));
      if (layout.bar) fireEvent.click(screen.getByTestId("graph-bar-concepts"));
      pressOf("beta-two").focus();
      rerender(tree(layout, null));
      rerender(tree(layout, 1));
      expect(document.activeElement).toBe(pressOf("beta-two"));
    });

    it(`keeps the open group open and gives focus back to the same member (${layout.band})`, () => {
      useGraphStore.setState({ view, selection: null });
      const { rerender } = render(tree(layout, 0));
      if (layout.bar) fireEvent.click(screen.getByTestId("graph-bar-concepts"));
      fireEvent.click(pressOf("beta-two"));
      const member = (): HTMLElement =>
        row("beta-two")
          .closest("li")
          ?.querySelector<HTMLElement>(
            `[data-node-id="${SHARED}"]`,
          ) as HTMLElement;
      member().focus();
      rerender(tree(layout, null));
      rerender(tree(layout, 1));
      expect(pressOf("beta-two").getAttribute("aria-expanded")).toBe("true");
      expect(member().closest("[hidden]")).toBeNull();
      expect(document.activeElement).toBe(member());
    });
  }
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

describe("the same words said again", () => {
  const tree = (layout: typeof WIDE) => (
    <GraphShell layout={layout}>
      <LegendBox drawn={false} />
    </GraphShell>
  );

  it("are read again within the time a line stays, and stay their whole time", () => {
    vi.useFakeTimers();
    const { rerender } = render(tree(WIDE));
    const said = screen.getByTestId("graph-said");
    const words = "Colour legend is closed in the bar. Focus is on its button.";
    screen.getByRole("button", { name: "inside the legend" }).focus();
    rerender(tree(NARROW));
    expect(said.textContent).toBe(words);
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    rerender(tree(WIDE));
    screen.getByRole("button", { name: "inside the legend" }).focus();
    rerender(tree(NARROW));
    // Emptied for one tick, so a screen reader hears a change.
    expect(said.textContent).toBe("");
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(said.textContent).toBe(words);
    act(() => {
      vi.advanceTimersByTime(SAID_MS - 2);
    });
    expect(said.textContent, "stays its whole time").toBe(words);
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(said.textContent).toBe("");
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
  function Running({ run }: { run: boolean }): null {
    const { setIngestRun } = useGraphBar();
    useEffect(() => setIngestRun(run), [run, setIngestRun]);
    return null;
  }

  it("names the run on the Ingest button and marks it, while the box is closed", () => {
    render(
      <GraphShell layout={PHONE}>
        <Running run />
      </GraphShell>,
    );
    const button = screen.getByTestId("graph-bar-ingest");
    expect(button.getAttribute("aria-label")).toBe(
      "Ingest a repository: running",
    );
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(screen.getByTestId("graph-bar-ingest-running")).toBeTruthy();
  });

  it("is the plain name with no run", () => {
    expect(barButtonName("ingest", false)).toBe("Ingest a repository");
    expect(barButtonName("legend", true)).toBe("Colour legend");
  });
});

describe("every box's frame", () => {
  const NAMES = {
    artifacts: "Artifacts",
    concepts: "Concepts",
    status: "Graph status",
    legend: "Colour legend",
    ingest: "Ingest a repository",
  } as const;
  const tree = (layout: typeof WIDE) => (
    <GraphShell layout={layout}>
      <LegendBox />
    </GraphShell>
  );

  it("is a title line and a Close in the bar's bands", () => {
    for (const layout of [NARROW, PHONE]) {
      render(tree(layout));
      for (const [box, name] of Object.entries(NAMES)) {
        fireEvent.click(screen.getByTestId(`graph-bar-${box}`), {
          detail: 1,
        });
        const title = document.querySelector<HTMLElement>(
          `[data-testid="graph-box-title"][data-box="${box}"]`,
        );
        expect(title?.querySelector("h2")?.textContent, box).toBe(name);
        expect(title?.closest(".hidden"), box).toBeNull();
        const close = screen.getByTestId(`graph-box-close-${box}`);
        expect(title?.contains(close), box).toBe(true);
        expect(close.getAttribute("aria-label"), box).toBe(`Close ${name}`);
        fireEvent.click(close);
        expect(
          screen.getByTestId(`graph-bar-${box}`).getAttribute("aria-expanded"),
          box,
        ).toBe("false");
      }
      cleanup();
    }
  });

  it("is a title line with no Close in the docked column", () => {
    render(tree(WIDE));
    const dock = screen.getByRole("complementary", { name: "Graph tools" });
    for (const [box, name] of Object.entries(NAMES)) {
      const title = dock.querySelector<HTMLElement>(
        `[data-testid="graph-box-title"][data-box="${box}"]`,
      );
      expect(title?.querySelector("h2")?.textContent, box).toBe(name);
    }
    expect(dock.querySelector('[data-testid^="graph-box-close-"]')).toBeNull();
  });
});

describe("a click on a bar button", () => {
  it("leaves focus on the button it closed the box with, as WebKit's click does not", () => {
    render(
      <GraphShell layout={NARROW}>
        <LegendBox />
      </GraphShell>,
    );
    const button = screen.getByTestId("graph-bar-legend");
    const other = screen.getByTestId("graph-bar-ingest");
    other.focus();
    fireEvent.click(button, { detail: 1 });
    expect(button.getAttribute("aria-expanded")).toBe("true");
    screen.getByRole("button", { name: "inside the legend" }).focus();
    fireEvent.click(button, { detail: 1 });
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(button);
  });
});

describe("Tab through an open box", () => {
  /** The canvas the frame hands Tab on to after the last button. */
  function CanvasHost(): React.ReactElement {
    // biome-ignore lint/a11y/noNoninteractiveTabindex: stands for the canvas, which takes keys
    return <div role="application" tabIndex={0} aria-label="Graph" />;
  }
  const tree = () => (
    <GraphShell layout={NARROW}>
      <CanvasHost />
      <LegendBox />
      <IngestBox />
    </GraphShell>
  );
  const tab = (shiftKey = false): void => {
    fireEvent.keyDown(document.activeElement ?? document.body, {
      key: "Tab",
      shiftKey,
    });
  };

  it("moves focus into a box a key press opened", () => {
    render(tree());
    const button = screen.getByTestId("graph-bar-legend");
    button.focus();
    fireEvent.click(button, { detail: 0 });
    expect(document.activeElement).toBe(
      screen.getByRole("button", { name: "inside the legend" }),
    );
  });

  it("goes from the button into the box, back to the button, and on to the next button", () => {
    render(tree());
    const button = screen.getByTestId("graph-bar-legend");
    fireEvent.click(button, { detail: 1 });
    expect(document.activeElement).toBe(button);
    const close = screen.getByTestId("graph-box-close-legend");
    const inside = screen.getByRole("button", { name: "inside the legend" });
    tab();
    expect(document.activeElement).toBe(close);
    tab(true);
    expect(document.activeElement).toBe(button);
    inside.focus();
    tab();
    expect(document.activeElement).toBe(screen.getByTestId("graph-bar-ingest"));
    tab(true);
    expect(document.activeElement).toBe(inside);
  });

  it("goes on to the canvas from the last control of the last button's box", () => {
    render(tree());
    fireEvent.click(screen.getByTestId("graph-bar-ingest"), { detail: 1 });
    screen.getByLabelText("Path").focus();
    tab();
    expect(document.activeElement).toBe(
      screen.getByRole("application", { name: "Graph" }),
    );
  });
});

/** The graph frame as the compact layout keeps it: still mounted while
 * another tab is shown, hidden then, with a terminal and a board button
 * outside it. */
function Workspace({
  hidden,
  children,
}: {
  hidden: boolean;
  children: React.ReactNode;
}): React.ReactElement {
  return (
    <>
      <div
        aria-hidden={hidden}
        className={hidden ? "invisible pointer-events-none" : undefined}
      >
        {/* The view's own surface, as FeatureSurface draws it: opening the
            graph focuses it. */}
        <section tabIndex={-1} aria-label="Graph" data-feature-surface="graph">
          <GraphShell layout={NARROW}>{children}</GraphShell>
        </section>
      </div>
      <textarea aria-label="terminal" />
      <button type="button">board button</button>
    </>
  );
}

/** A key pressed on `target`, and whether it reached the page's own
 * listener after the graph's: not stopped. */
function press(
  target: EventTarget,
  key: string,
): { event: KeyboardEvent; reached: boolean } {
  let reached = false;
  const hear = (): void => {
    reached = true;
  };
  window.addEventListener("keydown", hear);
  const event = new KeyboardEvent("keydown", {
    key,
    bubbles: true,
    cancelable: true,
  });
  act(() => {
    target.dispatchEvent(event);
  });
  window.removeEventListener("keydown", hear);
  return { event, reached };
}

describe("Escape and the bar's open box", () => {
  function openLegend(hidden: boolean) {
    const tree = (now: boolean) => (
      <Workspace hidden={now}>
        <LegendBox />
      </Workspace>
    );
    const result = render(tree(false));
    const button = screen.getByTestId("graph-bar-legend");
    fireEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("true");
    if (hidden) result.rerender(tree(true));
    return { button, inside: screen.getByText("inside the legend") };
  }

  it("closes the box when Escape is pressed inside it", () => {
    const { button, inside } = openLegend(false);
    inside.focus();
    const { event } = press(inside, "Escape");
    expect(event.defaultPrevented).toBe(true);
    expect(button.getAttribute("aria-expanded")).toBe("false");
  });

  it("closes the box when Escape is pressed with focus on the view's own surface, as opening the graph leaves it", () => {
    const { button } = openLegend(false);
    const surface = screen.getByRole("region", { name: "Graph" });
    surface.focus();
    const { event } = press(surface, "Escape");
    expect(event.defaultPrevented).toBe(true);
    expect(button.getAttribute("aria-expanded")).toBe("false");
  });

  it("leaves Escape from outside the frame alone", () => {
    const { button } = openLegend(false);
    const board = screen.getByRole("button", { name: "board button" });
    board.focus();
    const { event, reached } = press(board, "Escape");
    expect(event.defaultPrevented).toBe(false);
    expect(reached).toBe(true);
    expect(button.getAttribute("aria-expanded")).toBe("true");
  });

  it("leaves Escape in a terminal alone while the graph is hidden behind its tab", () => {
    const { button } = openLegend(true);
    const terminal = screen.getByLabelText("terminal");
    terminal.focus();
    const { event, reached } = press(terminal, "Escape");
    expect(event.defaultPrevented).toBe(false);
    expect(reached).toBe(true);
    expect(button.getAttribute("aria-expanded")).toBe("true");
  });

  it("leaves Escape alone while the graph is hidden, even from inside the box", () => {
    const { button, inside } = openLegend(true);
    const { event, reached } = press(inside, "Escape");
    expect(event.defaultPrevented).toBe(false);
    expect(reached).toBe(true);
    expect(button.getAttribute("aria-expanded")).toBe("true");
  });
});

describe("which keys the canvas takes, and from where", () => {
  const KEYS = [
    "Escape",
    "p",
    "f",
    "ArrowUp",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
    "Enter",
  ];
  const SPATIAL = new Set([
    "ArrowUp",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
    "Enter",
  ]);

  /** The graph's view as the page draws it: the view's surface around the
   * frame, which holds the bar, the canvas and the info box with its list,
   * and another pane beside it. */
  function view() {
    const make = <K extends keyof HTMLElementTagNameMap>(
      tag: K,
      parent: Element,
      label: string,
    ): HTMLElementTagNameMap[K] => {
      const node = document.createElement(tag);
      node.setAttribute("aria-label", label);
      parent.append(node);
      return node;
    };
    const surface = make("section", document.body, "Graph");
    surface.dataset.featureSurface = "graph";
    surface.tabIndex = -1;
    const frame = make("div", surface, "frame");
    const bar = make("button", frame, "Legend");
    const host = make("div", frame, "graph canvas");
    host.tabIndex = 0;
    const box = make("section", frame, "Node detail");
    const pin = make("button", box, "Pin");
    const list = make("ul", box, "links");
    list.dataset.stageList = "";
    const row = make("button", make("li", list, "row"), "a link");
    const field = make("input", box, "filter");
    const pane = make("div", document.body, "board");
    const other = make("button", pane, "board button");
    return { surface, frame, bar, host, pin, row, field, other };
  }

  /** Whether the canvas takes `key` pressed on `target` in `at`. */
  function takes(
    at: ReturnType<typeof view>,
    target: EventTarget,
    key: string,
  ): boolean {
    let taken: boolean | null = null;
    const hear = (event: Event): void => {
      taken = canvasTakesKey(
        event as KeyboardEvent,
        (e) => keyFromFrame(e.target, at.frame, false),
        at.host,
      );
    };
    window.addEventListener("keydown", hear);
    target.dispatchEvent(
      new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }),
    );
    window.removeEventListener("keydown", hear);
    if (taken === null) throw new Error("the key never reached the window");
    return taken;
  }

  afterEach(() => {
    document.body.replaceChildren();
  });

  it("takes every key from the canvas, the list's rows and the view's surface", () => {
    const at = view();
    for (const from of [at.host, at.row, at.surface]) {
      for (const key of KEYS) {
        expect(
          takes(at, from, key),
          `${from.getAttribute("aria-label")} ${key}`,
        ).toBe(true);
      }
    }
  });

  it("leaves the arrows and Enter to a bar button or an info box button, and takes the rest", () => {
    const at = view();
    for (const from of [at.bar, at.pin]) {
      for (const key of KEYS) {
        expect(
          takes(at, from, key),
          `${from.getAttribute("aria-label")} ${key}`,
        ).toBe(!SPATIAL.has(key));
      }
    }
  });

  it("takes no key from a text field or another pane", () => {
    const at = view();
    for (const from of [at.field, at.other]) {
      for (const key of KEYS) {
        expect(
          takes(at, from, key),
          `${from.getAttribute("aria-label")} ${key}`,
        ).toBe(false);
      }
    }
  });

  it("takes no key with Alt, Ctrl or Cmd held, or once taken already", () => {
    const at = view();
    for (const held of ["altKey", "ctrlKey", "metaKey"] as const) {
      let taken: boolean | null = null;
      const hear = (event: Event): void => {
        taken = canvasTakesKey(
          event as KeyboardEvent,
          (e) => keyFromFrame(e.target, at.frame, false),
          at.host,
        );
      };
      window.addEventListener("keydown", hear);
      at.host.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: "ArrowDown",
          bubbles: true,
          [held]: true,
        }),
      );
      window.removeEventListener("keydown", hear);
      expect(taken, held).toBe(false);
    }
  });
});

describe("the graph's keys", () => {
  /** The canvas's key listener as the canvas runs it: it acts on a key only
   * when {@link canvasTakesKey} lets it. */
  function CanvasKeys({ acted }: { acted: string[] }): React.ReactElement {
    const { keyFromFrame } = useGraphBar();
    const hostRef = useRef<HTMLDivElement>(null);
    useEffect(() => {
      const onKey = (event: KeyboardEvent): void => {
        if (!canvasTakesKey(event, keyFromFrame, hostRef.current)) return;
        event.preventDefault();
        acted.push(event.key);
      };
      window.addEventListener("keydown", onKey);
      return () => window.removeEventListener("keydown", onKey);
    }, [acted, keyFromFrame]);
    return (
      <>
        <div
          ref={hostRef}
          role="application"
          aria-label="graph canvas"
          // biome-ignore lint/a11y/noNoninteractiveTabindex: the canvas takes focus as the real one does
          tabIndex={0}
        />
        <section aria-label="Node detail">
          <button type="button">Pin</button>
        </section>
      </>
    );
  }

  const KEYS = ["Escape", "p", "P", "f", "F", "ArrowDown", "Enter"];
  /** The keys a button in the info box keeps for itself. */
  const BUTTON_KEYS = new Set(["ArrowDown", "Enter"]);

  function renderKeys(hidden = false) {
    const acted: string[] = [];
    const tree = (now: boolean) => (
      <Workspace hidden={now}>
        <CanvasKeys acted={acted} />
      </Workspace>
    );
    const result = render(tree(hidden));
    return { acted, rerender: (now: boolean) => result.rerender(tree(now)) };
  }

  it("act from the canvas, and from the info box all but the keys its buttons keep", () => {
    const { acted } = renderKeys();
    const canvas = screen.getByRole("application", { name: "graph canvas" });
    const pin = screen.getByRole("button", { name: "Pin" });
    for (const from of [canvas, pin]) {
      for (const key of KEYS) {
        acted.length = 0;
        from.focus();
        const { event } = press(from, key);
        const acts = from === canvas || !BUTTON_KEYS.has(key);
        expect(acted, key).toEqual(acts ? [key] : []);
        expect(event.defaultPrevented, key).toBe(acts);
      }
    }
  });

  it("act with focus on the view's own surface, where opening the graph puts it", () => {
    const { acted } = renderKeys();
    const surface = screen.getByRole("region", { name: "Graph" });
    for (const key of KEYS) {
      acted.length = 0;
      surface.focus();
      const { event } = press(surface, key);
      expect(acted, key).toEqual([key]);
      expect(event.defaultPrevented, key).toBe(true);
    }
    // The same focus with the key sent from the window, then from the body.
    acted.length = 0;
    surface.focus();
    (document.activeElement as HTMLElement | null)?.blur();
    press(document.body, "f");
    expect(acted).toEqual(["f"]);
  });

  it("leave every key on the view's surface alone while the graph is hidden", () => {
    const { acted } = renderKeys(true);
    const surface = screen.getByRole("region", { name: "Graph", hidden: true });
    for (const key of KEYS) {
      const { event, reached } = press(surface, key);
      expect(acted, key).toEqual([]);
      expect(event.defaultPrevented, key).toBe(false);
      expect(reached, key).toBe(true);
    }
  });

  it("leave every key pressed on a board button alone, untouched", () => {
    const { acted } = renderKeys();
    const board = screen.getByRole("button", { name: "board button" });
    for (const key of KEYS) {
      board.focus();
      const { event, reached } = press(board, key);
      expect(acted, key).toEqual([]);
      expect(event.defaultPrevented, key).toBe(false);
      expect(reached, key).toBe(true);
    }
  });

  it("leave every key alone while the graph is hidden behind another tab", () => {
    const { acted } = renderKeys(true);
    const canvas = screen.getByRole("application", {
      name: "graph canvas",
      hidden: true,
    });
    for (const target of [canvas, document.body]) {
      for (const key of KEYS) {
        const { event, reached } = press(target, key);
        expect(acted, key).toEqual([]);
        expect(event.defaultPrevented, key).toBe(false);
        expect(reached, key).toBe(true);
      }
    }
  });

  it("act on a key with focus on the page's body only when the last press was in the graph", () => {
    const { acted } = renderKeys();
    const canvas = screen.getByRole("application", { name: "graph canvas" });
    const board = screen.getByRole("button", { name: "board button" });
    fireEvent.pointerDown(canvas);
    (document.activeElement as HTMLElement | null)?.blur();
    press(document.body, "f");
    expect(acted).toEqual(["f"]);
    fireEvent.pointerDown(board);
    const { event } = press(document.body, "f");
    expect(acted).toEqual(["f"]);
    expect(event.defaultPrevented).toBe(false);
  });
});
