// @vitest-environment jsdom

import { useEffect, useRef } from "react";
import { desktop } from "@/features/kanban/desktop.test-support";
import type {
  ArtifactSummary,
  GraphHead,
  GraphWindowQuery,
  HyllaClient,
  Scope,
} from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { useGraphStore } from "./store";
import { useArtifacts } from "./useArtifacts";
import { useGraphData } from "./useGraphData";

const ARTIFACT = { artifact_id: "hylla-fixture/e2e-seed", branch: "main" };
const SCOPE: Scope = { Artifact: ARTIFACT };
const HEAD: GraphHead = { node_count: 1, edge_count: 0, max_snapshot: 1 };
const NODE = "hylla-fixture/e2e-seed@main/src/pricing.rs/line_cents";
const GROUPS = [
  {
    concept_id: "__corpus__@concepts/money",
    slug: "money",
    summary: "Amounts in cents.",
    members: [NODE],
  },
];
const NAVIGATION = {
  counts: {
    raw_nodes: 1,
    included_nodes: 1,
    excluded_by_kind: {},
    drawn_edges: 0,
    crossing_edges: 0,
    filtered_edges: 0,
    unresolved_edges: 0,
  },
  window: "concept-window",
  next: null,
  edge_next: null,
  edge_class: "drawn",
  window_size: "whole_corpus",
};
const REPLY = {
  graph: {
    ids: [NODE],
    relations: [],
    nodes: [[0, "line_cents", "code.function_item", false, false]],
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
    concept_groups: GROUPS,
  },
  navigation: NAVIGATION,
};

function recorder(): {
  queries: () => GraphWindowQuery[];
  client: HyllaClient;
} {
  const d = desktop({
    hylla_list_artifacts: (): ArtifactSummary[] => [
      { artifact: ARTIFACT, meta: {} } as ArtifactSummary,
    ],
    hylla_graph_head: (): GraphHead => HEAD,
    hylla_graph_reads_settings: () => ({
      registration_lease_ms: 1000,
      registration_max_inflight: 2,
    }),
    hylla_graph_view_register: ({ requestId }) => {
      expect(requestId).toEqual(expect.any(String));
    },
    hylla_graph_view_cancel: () => undefined,
    hylla_graph_window: ({ requestId, query }) => {
      expect(d.calls("hylla_graph_view_register")).toContainEqual({
        requestId,
      });
      expect(d.calls("hylla_graph_reads_settings")).toHaveLength(1);
      expect(query).toEqual({
        scope: SCOPE,
        kinds: [],
        position: "first",
        edge_after: null,
        edge_class: "drawn",
      });
      return REPLY;
    },
    hylla_graph_stats: () => ({ node_count: 1, edge_count: 0 }),
    hylla_enrichment_coverage: () => ({ coverage_ratio: 0 }),
  });
  return {
    queries: () =>
      d.calls("hylla_graph_window").map((c) => c.query as GraphWindowQuery),
    client: d.client,
  };
}

let savedStore: ReturnType<typeof useGraphStore.getState>;
beforeEach(() => {
  savedStore = useGraphStore.getState();
  useGraphStore.setState(useGraphStore.getInitialState(), true);
});
afterEach(() => {
  cleanup();
  clearMocks();
  useGraphStore.setState(savedStore, true);
});

async function expectConceptWindow(queries: () => GraphWindowQuery[]) {
  await waitFor(() => expect(queries()).toHaveLength(1));
  await waitFor(() =>
    expect(useGraphStore.getState().view?.nodes[0]?.name).toBe("line_cents"),
  );
  expect(useGraphStore.getState().view?.concept_groups).toEqual(GROUPS);
  expect(useGraphStore.getState().view?.navigation).toEqual(NAVIGATION);
  expect(useGraphStore.getState().status).toBe("ready");
}

describe("production graph-window routes retain concept groups", () => {
  it("preserves groups and navigation on bootstrap", async () => {
    const { queries, client } = recorder();
    function Probe(): null {
      useGraphData(client);
      return null;
    }
    render(<Probe />);
    await expectConceptWindow(queries);
  });
  it("preserves groups and navigation when the picker switches scope", async () => {
    const { queries, client } = recorder();
    function Probe(): null {
      const { selectArtifact } = useArtifacts(client);
      const selected = useRef(false);
      useEffect(() => {
        if (selected.current) return;
        selected.current = true;
        void selectArtifact(ARTIFACT);
      }, [selectArtifact]);
      return null;
    }
    render(<Probe />);
    await expectConceptWindow(queries);
  });
});
