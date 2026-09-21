// @vitest-environment jsdom

/**
 * THE ROUTE TEST. Concepts reach the pane only if the PRODUCTION fetch asks for
 * them, and nothing else in this repo can see that: the pane's own suite mounts
 * a store someone else filled, and `client.test.ts` passes the flag in by hand.
 *
 * So both writers of `useGraphStore.view` are driven here through their real
 * code paths against a stub transport, and the recorded query is read back.
 * Flip either `include_concept_groups` to `false` and these two go red while
 * every other suite stays green — which is the state this file exists to end.
 */

import type {
  ArtifactSummary,
  GraphHead,
  GraphView,
  GraphViewQuery,
  HyllaClient,
  Scope,
} from "@/lib/hylla";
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

/** Records every `graph_view` query the code under test issues. */
function recorder(): { queries: GraphViewQuery[]; client: HyllaClient } {
  const queries: GraphViewQuery[] = [];
  const client = {
    listArtifacts: async (): Promise<ArtifactSummary[]> => [
      { artifact: ARTIFACT, meta: {} } as ArtifactSummary,
    ],
    graphHead: async (): Promise<GraphHead> => HEAD,
    graphView: async (query: GraphViewQuery): Promise<GraphView> => {
      queries.push(query);
      return VIEW;
    },
    graphStats: async () => ({ node_count: 1, edge_count: 0 }),
    enrichmentCoverage: async () => ({ coverage_ratio: 0 }),
  } as unknown as HyllaClient;
  return { queries, client };
}

afterEach(cleanup);

describe("the production graph_view route asks for concept groups", () => {
  it("does so on the graph window's own bootstrap", async () => {
    const { queries, client } = recorder();
    function Probe(): null {
      useGraphData(client);
      return null;
    }
    render(<Probe />);

    await waitFor(() => expect(queries.length).toBeGreaterThan(0));
    expect(
      queries[0].include_concept_groups,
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
      expect(queries.some((q) => q.scope !== undefined)).toBe(true),
    );
    const switched = queries.find(
      (q) => JSON.stringify(q.scope) === JSON.stringify(SCOPE),
    );
    expect(switched, "scope switch issues a graph_view").toBeDefined();
    expect(
      switched?.include_concept_groups,
      "useArtifacts.switchTo must request concept groups",
    ).toBe(true);
  });
});
