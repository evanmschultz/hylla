// @vitest-environment jsdom

/**
 * THE ROUTE TEST. Concepts reach the pane only if the PRODUCTION fetch asks for
 * them, and nothing else in this repo can see that: the pane's own suite mounts
 * a store someone else filled, and `client.test.ts` passes the flag in by hand.
 *
 * So both ways a view is read, the bootstrap and a pick in the artifact
 * picker, are driven here through their real code paths and Hylla's own
 * client, on a desktop that records each query. Flip `include_concept_groups`
 * to `false` and these two go red while every other suite stays green — which
 * is the state this file exists to end.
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
import { graphReplies } from "./compactGraph.test-support";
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
    edges_left_out: 0,
  },
  concept_groups: [],
} as GraphView;

/** A desktop holding one artifact, recording every `graph_open` query. */
function recorder(): { queries: () => GraphViewQuery[]; client: HyllaClient } {
  const graph = graphReplies();
  const d = desktop({
    hylla_list_artifacts: (): ArtifactSummary[] => [
      { artifact: ARTIFACT, meta: {} } as ArtifactSummary,
    ],
    hylla_graph_published: (): GraphHead => HEAD,
    hylla_graph_open: () => graph.open(VIEW),
    hylla_graph_part: graph.part,
    hylla_graph_stats: () => ({ node_count: 1, edge_count: 0 }),
    hylla_enrichment_coverage: () => ({ coverage_ratio: 0 }),
  });
  return {
    queries: () =>
      d.calls("hylla_graph_open").map((c) => c.query as GraphViewQuery),
    client: d.client,
  };
}

afterEach(() => {
  cleanup();
  clearMocks();
});

describe("the production graph_open route asks for concept groups", () => {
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
    let select: (ref: typeof ARTIFACT) => void = () => {};
    function Probe(): null {
      useGraphData(client);
      select = useArtifacts(client).selectArtifact;
      return null;
    }
    render(<Probe />);
    await waitFor(() => expect(queries()).toHaveLength(1));

    select(ARTIFACT);
    await waitFor(() => expect(queries()).toHaveLength(2));
    const switched = queries()[1];
    expect(
      JSON.stringify(switched?.scope),
      "scope switch issues a graph_open",
    ).toBe(JSON.stringify(SCOPE));
    expect(
      switched?.include_concept_groups,
      "a pick's read must request concept groups",
    ).toBe(true);
  });
});
