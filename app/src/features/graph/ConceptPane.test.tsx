// @vitest-environment jsdom

/**
 * Locks what a person can DO with the concept pane, and the two defects a
 * prior attempt shipped.
 *
 * (1) `aria-controls` NAMING A REAL ELEMENT. The earlier pane pointed every row
 *     at an id nothing rendered, which no snapshot and no wire test can see.
 *     The assertion below resolves each value through `getElementById`, so a
 *     body that is conditionally mounted — the usual way this breaks — fails.
 * (2) THE ROW IS LABELLED FROM THE SLUG, and an open row shows the wire
 *     `summary` (the grounded sentence) under the label; a row without one
 *     shows nothing there. Both are asserted on rendered text.
 */

import type { GraphView } from "@/lib/hylla";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ConceptPane, conceptLabel } from "./ConceptPane";
import { useGraphStore } from "./store";

const ARTIFACT = "hylla-fixture/e2e-seed@main";

/** A member id shaped exactly as the live wire serves one. */
function member(path: string): string {
  return `${ARTIFACT}/${path}`;
}

/** The three groups the seeded corpus actually serves, trimmed to two here. */
function view(): GraphView {
  return {
    nodes: [
      {
        id: member("src/pricing.rs/line_cents"),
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
        concept_id: "__corpus__@concepts/money-in-minor-units",
        slug: "money-in-minor-units",
        // The grounded summary the seeded corpus mints.
        summary: "money handled as whole minor units",
        summary_missing: false,
        members: [
          member("src/pricing.rs/line_cents"),
          member("src/report.rs/format_cents"),
        ],
      },
    ],
  } as GraphView;
}

/** A group row's one button, which says whether the group is open. */
function pressOf(row: HTMLElement): HTMLElement {
  return within(row).getByRole("button");
}

function mount(focusNode = vi.fn(() => true)) {
  useGraphStore.setState({ view: view(), selection: null, status: "ready" });
  render(<ConceptPane focusNode={focusNode} />);
  return focusNode;
}

afterEach(() => {
  cleanup();
  useGraphStore.setState({ view: null, selection: null, status: "idle" });
});

describe("ConceptPane", () => {
  it("names the group in words, never the raw slug, and hides the summary while closed", () => {
    mount();
    expect(screen.getByTestId("concept-row").textContent).toContain(
      "Money in minor units",
    );
    // The slug is never shown: not as copy, and not on hover.
    expect(screen.getByTestId("concept-pane").textContent).not.toContain(
      "money-in-minor-units",
    );
    expect(screen.getByTestId("concept-pane").textContent).not.toContain(
      "money handled as whole minor units",
    );
    expect(screen.getByTestId("concept-row").hasAttribute("title")).toBe(false);
  });

  it("shows the summary of an expanded row", () => {
    mount();
    fireEvent.click(screen.getByTestId("concept-row"));
    const summary = screen.getByTestId("concept-summary");
    expect(summary.textContent).toBe("money handled as whole minor units");
    expect(screen.getByTestId("concept-row").contains(summary)).toBe(false);
  });

  it("shows no summary for a row that has none", () => {
    const base = view();
    useGraphStore.setState({
      view: {
        ...base,
        concept_groups: [{ ...base.concept_groups[0], summary: "  " }],
      },
      selection: null,
      status: "ready",
    });
    render(<ConceptPane focusNode={() => true} />);
    fireEvent.click(screen.getByTestId("concept-row"));
    expect(screen.queryByTestId("concept-summary")).toBeNull();
    expect(screen.getByTestId("concept-pane").textContent).not.toContain(
      "undefined",
    );
  });

  it("says a group's summary is not finished, in words, when the wire marks it missing", () => {
    const base = view();
    useGraphStore.setState({
      view: {
        ...base,
        concept_groups: [
          { ...base.concept_groups[0], summary: "", summary_missing: true },
        ],
      },
      selection: null,
      status: "ready",
    });
    render(<ConceptPane focusNode={() => true} />);
    // The row and its members still show; only the summary is not there yet.
    expect(screen.getByTestId("concept-row").textContent).toContain(
      "Money in minor units",
    );
    fireEvent.click(screen.getByTestId("concept-row"));
    expect(screen.queryByTestId("concept-summary")).toBeNull();
    expect(screen.getByTestId("concept-summary-missing").textContent).toBe(
      "No summary yet.",
    );
    expect(screen.getAllByTestId("concept-member")).toHaveLength(2);
  });

  it("shows only the missing note when the wire marks a summary missing beside a non-blank one", () => {
    const base = view();
    useGraphStore.setState({
      view: {
        ...base,
        concept_groups: [{ ...base.concept_groups[0], summary_missing: true }],
      },
      selection: null,
      status: "ready",
    });
    render(<ConceptPane focusNode={() => true} />);
    fireEvent.click(screen.getByTestId("concept-row"));
    expect(screen.getByTestId("concept-summary-missing").textContent).toBe(
      "No summary yet.",
    );
    expect(screen.queryByTestId("concept-summary")).toBeNull();
    expect(screen.getByTestId("concept-pane").textContent).not.toContain(
      "money handled as whole minor units",
    );
  });

  it("points every aria-controls at an element that exists", () => {
    mount();
    const rows = screen.getAllByTestId("concept-row");
    expect(rows.length).toBeGreaterThan(0);
    for (const row of rows) {
      const target = pressOf(row).getAttribute("aria-controls");
      expect(target, "row carries aria-controls").toBeTruthy();
      expect(
        document.getElementById(target as string),
        `aria-controls="${target}" resolves`,
      ).not.toBeNull();
    }
  });

  it("expands a group to its members and navigates to one", () => {
    const focusNode = mount();
    const row = screen.getByTestId("concept-row");
    expect(pressOf(row).getAttribute("aria-expanded")).toBe("false");
    expect((screen.getByTestId("concept-members") as HTMLElement).hidden).toBe(
      true,
    );

    // The group's name opens it, not only its arrow.
    fireEvent.click(within(row).getByText("Money in minor units"));
    expect(pressOf(row).getAttribute("aria-expanded")).toBe("true");
    expect((screen.getByTestId("concept-members") as HTMLElement).hidden).toBe(
      false,
    );

    const members = screen.getAllByTestId("concept-member");
    expect(members).toHaveLength(2);
    fireEvent.click(members[0]);
    expect(useGraphStore.getState().selection).toBe(
      member("src/pricing.rs/line_cents"),
    );
    expect(focusNode).toHaveBeenCalledWith(member("src/pricing.rs/line_cents"));
  });

  it("marks a member the current view does not hold", () => {
    mount();
    fireEvent.click(screen.getByTestId("concept-row"));
    const members = screen.getAllByTestId("concept-member");
    // `format_cents` is absent from `view().nodes`, so the canvas cannot hold it.
    expect(members[1].textContent).toContain("not in this view");
    expect(members[0].textContent).not.toContain("not in this view");
  });

  it("reads a member's real name, even one holding '/'", () => {
    // The first two names hold a `/` outside any brackets or quotes.
    // Ingest escapes '/' inside a name as %2F, so each id below is one ingest
    // mints. The first two are in the view (named from the node), the rest are
    // not (named from the decoded segment).
    const inView = [
      { path: "src/frac.ts/num/Frac/a%2Fb", name: "a/b" },
      { path: "src/frac.ts/num/Box<4 %2F 2>", name: "Box<4 / 2>" },
    ];
    const offView = [
      { path: "shapes.ts/Box/anonymous/['a%2Fb']", name: "['a/b']" },
      { path: 'ambient.d.ts/anonymous/"pkg%2Fsub"', name: '"pkg/sub"' },
    ];
    const base = view();
    useGraphStore.setState({
      view: {
        ...base,
        nodes: inView.map(({ path, name }) => ({
          id: member(path),
          name,
          kind: "code.function_definition",
          has_children: false,
          enriched: false,
        })),
        concept_groups: [
          {
            ...base.concept_groups[0],
            members: [...inView, ...offView].map(({ path }) => member(path)),
          },
        ],
      },
      selection: null,
      status: "ready",
    });
    render(<ConceptPane focusNode={() => true} />);
    fireEvent.click(screen.getByTestId("concept-row"));

    const rows = screen.getAllByTestId("concept-member").map((m) => {
      const [leaf, where] = Array.from(m.children).map((c) => c.textContent);
      return { leaf, where };
    });
    expect(rows).toEqual([
      { leaf: "a/b", where: "src/frac.ts/num/Frac" },
      { leaf: "Box<4 / 2>", where: "src/frac.ts/num" },
      { leaf: "['a/b']", where: "shapes.ts/Box/anonymous · not in this view" },
      { leaf: '"pkg/sub"', where: "ambient.d.ts/anonymous · not in this view" },
    ]);
  });

  it("says the corpus is empty rather than rendering a blank box", () => {
    useGraphStore.setState({
      view: { ...view(), concept_groups: [] },
      status: "ready",
    });
    render(<ConceptPane focusNode={() => true} />);
    expect(screen.getByTestId("concept-pane-empty").textContent).toContain(
      "None in this corpus yet",
    );
  });

  it("never uses the reserved topological word", () => {
    mount();
    expect(
      screen.getByTestId("concept-pane").textContent?.toLowerCase(),
    ).not.toContain("communit");
  });
});

describe("conceptLabel", () => {
  it("renders a slug as words", () => {
    expect(conceptLabel("money-in-minor-units")).toBe("Money in minor units");
    expect(conceptLabel("stock_shortfall")).toBe("Stock shortfall");
  });
});
