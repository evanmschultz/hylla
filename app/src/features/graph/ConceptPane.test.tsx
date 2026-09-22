// @vitest-environment jsdom

/**
 * Locks what a person can DO with the concept pane, and the two defects a
 * prior attempt shipped.
 *
 * (1) `aria-controls` NAMING A REAL ELEMENT. The earlier pane pointed every row
 *     at an id nothing rendered, which no snapshot and no wire test can see.
 *     The assertion below resolves each value through `getElementById`, so a
 *     body that is conditionally mounted — the usual way this breaks — fails.
 * (2) THE WIRE `summary` IS THE SLUG. Rendering it as a description would show
 *     `money-in-minor-units` where a reader expects prose; the pane derives a
 *     label from the slug instead, and that is asserted on rendered text.
 */

import type { GraphView } from "@/lib/hylla";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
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
    },
    concept_groups: [
      {
        concept_id: "__corpus__@concepts/money-in-minor-units",
        slug: "money-in-minor-units",
        // The live wire repeats the slug here; the pane must not print it.
        summary: "money-in-minor-units",
        members: [
          member("src/pricing.rs/line_cents"),
          member("src/report.rs/format_cents"),
        ],
      },
    ],
  } as GraphView;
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
  it("names the group in words, never the raw slug or the wire summary", () => {
    mount();
    expect(screen.getByTestId("concept-row").textContent).toContain(
      "Money in minor units",
    );
    // The slug survives only as the row's tooltip, never as visible copy.
    expect(screen.getByTestId("concept-pane").textContent).not.toContain(
      "money-in-minor-units",
    );
    expect(screen.getByTestId("concept-row").getAttribute("title")).toBe(
      "money-in-minor-units",
    );
  });

  it("points every aria-controls at an element that exists", () => {
    mount();
    const rows = screen.getAllByTestId("concept-row");
    expect(rows.length).toBeGreaterThan(0);
    for (const row of rows) {
      const target = row.getAttribute("aria-controls");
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
    expect(row.getAttribute("aria-expanded")).toBe("false");
    expect((screen.getByTestId("concept-members") as HTMLElement).hidden).toBe(
      true,
    );

    fireEvent.click(row);
    expect(row.getAttribute("aria-expanded")).toBe("true");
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
