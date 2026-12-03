// @vitest-environment jsdom

/**
 * The packages switch: off by default, named for a screen reader, and each
 * press asks the core for the view with packages, or without, through the
 * production read.
 */

import { desktop } from "@/features/kanban/desktop.test-support";
import type {
  ArtifactSummary,
  GraphHead,
  GraphView,
  GraphViewQuery,
} from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import * as React from "react";
import { afterEach, describe, expect, it } from "vitest";
import {
  type GraphPackages,
  PACKAGES_NAME,
  PACKAGES_WORD,
  PackagesSwitch,
} from "./PackagesSwitch";
import { useGraphStore } from "./store";
import { useGraphData } from "./useGraphData";
import { useGraphPackages } from "./useGraphPaneLayout";

const ARTIFACT = { artifact_id: "hylla-fixture/e2e-seed", branch: "main" };

const VIEW: GraphView = {
  nodes: [
    {
      id: "hylla-fixture/e2e-seed@main/src/pricing.rs/line_cents",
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
  concept_groups: [],
};

afterEach(() => {
  cleanup();
  clearMocks();
  useGraphStore.getState().setIncludePackages(false);
});

/** The switch as the page holds it: its kept choice, kept for the page only. */
function Held(): React.ReactElement {
  const [value, setValue] = useGraphPackages(null);
  React.useEffect(() => {
    useGraphStore.getState().setIncludePackages(value === "shown");
  }, [value]);
  return <PackagesSwitch value={value} onChange={setValue} touch={false} />;
}

describe("the packages switch", () => {
  it("is off by default, shows its word and reads its full name", () => {
    render(<Held />);
    const control = screen.getByRole("switch", { name: PACKAGES_NAME });
    expect(control.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByTestId("graph-packages").textContent).toBe(
      PACKAGES_WORD,
    );
    expect(useGraphStore.getState().includePackages).toBe(false);
  });

  it("toggles on a press and off on the next", () => {
    const seen: GraphPackages[] = [];
    function Probe(): React.ReactElement {
      const [value, setValue] = React.useState<GraphPackages>("hidden");
      return (
        <PackagesSwitch
          value={value}
          onChange={(next) => {
            seen.push(next);
            setValue(next);
          }}
          touch={false}
        />
      );
    }
    render(<Probe />);
    const control = screen.getByRole("switch", { name: PACKAGES_NAME });
    fireEvent.click(control);
    expect(control.getAttribute("aria-checked")).toBe("true");
    fireEvent.click(control);
    expect(control.getAttribute("aria-checked")).toBe("false");
    expect(seen).toEqual(["shown", "hidden"]);
  });

  it("asks the read without packages, then with them once turned on", async () => {
    const d = desktop({
      hylla_list_artifacts: (): ArtifactSummary[] => [
        { artifact: ARTIFACT, meta: {} } as ArtifactSummary,
      ],
      hylla_graph_head: (): GraphHead => ({
        node_count: 1,
        edge_count: 0,
        max_snapshot: 1,
      }),
      hylla_graph_view: (): GraphView => VIEW,
    });
    const queries = () =>
      d.calls("hylla_graph_view").map((c) => c.query as GraphViewQuery);
    function Page(): React.ReactElement {
      useGraphData(d.client);
      return <Held />;
    }
    render(<Page />);
    await waitFor(() => expect(queries()).toHaveLength(1));
    expect("include_packages" in queries()[0]).toBe(false);

    act(() => {
      fireEvent.click(screen.getByRole("switch", { name: PACKAGES_NAME }));
    });
    await waitFor(() => expect(queries()).toHaveLength(2));
    expect(queries()[1].include_packages).toBe(true);
    expect(useGraphStore.getState().includePackages).toBe(true);
  });
});
