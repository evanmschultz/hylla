// @vitest-environment jsdom

/**
 * THE ROUTE TEST. Concepts reach the pane only if the PRODUCTION fetch asks for
 * them, and nothing else in this repo can see that: the pane's own suite mounts
 * a store someone else filled, and `client.test.ts` passes the flag in by hand.
 *
 * So both writers of `useGraphStore.view` are driven here through their real
 * code paths and Hylla's own client, on a desktop that records each query.
 * Flip either `include_concept_groups` to `false` and these two go red while
 * every other suite stays green — which is the state this file exists to end.
 */

import { desktop } from "@/features/kanban/desktop.test-support";
import type {
  ArtifactSummary,
  GraphHead,
  GraphView,
  GraphViewQuery,
  HyllaClient,
  Scope,
} from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { useArtifacts } from "./useArtifacts";
import { useGraphData } from "./useGraphData";

const ARTIFACT = { artifact_id: "hylla-fixture/e2e-seed", branch: "main" };
const SCOPE: Scope = { Artifact: ARTIFACT };

const HEAD: GraphHead = { node_count: 1, edge_count: 0, max_snapshot: 1 };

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
  },
  concept_groups: [],
} as GraphView;

/** A desktop holding one artifact, recording every `graph_view` query. */
function recorder(): { queries: () => GraphViewQuery[]; client: HyllaClient } {
  const d = desktop({
    hylla_list_artifacts: (): ArtifactSummary[] => [
      { artifact: ARTIFACT, meta: {} } as ArtifactSummary,
    ],
    hylla_graph_head: (): GraphHead => HEAD,
    hylla_graph_view: (): GraphView => VIEW,
    hylla_graph_stats: () => ({ node_count: 1, edge_count: 0 }),
    hylla_enrichment_coverage: () => ({ coverage_ratio: 0 }),
  });
  return {
    queries: () =>
      d.calls("hylla_graph_view").map((c) => c.query as GraphViewQuery),
    client: d.client,
  };
}

afterEach(() => {
  cleanup();
  clearMocks();
});

describe("the production graph_view route asks for concept groups", () => {
  it("does so on the graph window's own bootstrap", async () => {
    const { queries, client } = recorder();
    function Probe(): null {
      useGraphData(client);
      return null;
    }
    render(<Probe />);

    await waitFor(() => expect(queries().length).toBeGreaterThan(0));
    expect(
      queries()[0].include_concept_groups,
      "useGraphData bootstrap must request concept groups",
    ).toBe(true);
  });

  it("does so when the artifact picker switches scope", async () => {
    const { queries, client } = recorder();
    function Probe(): null {
      const { selectArtifact } = useArtifacts(client);
      // Fired from render-effect order is enough: the assertion waits on the
      // recorded query, not on a click.
      void selectArtifact(ARTIFACT);
      return null;
    }
    render(<Probe />);

    await waitFor(() =>
      expect(queries().some((q) => q.scope !== undefined)).toBe(true),
    );
    const switched = queries().find(
      (q) => JSON.stringify(q.scope) === JSON.stringify(SCOPE),
    );
    expect(switched, "scope switch issues a graph_view").toBeDefined();
    expect(
      switched?.include_concept_groups,
      "useArtifacts.switchTo must request concept groups",
    ).toBe(true);
  });
});
