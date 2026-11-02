// @vitest-environment jsdom
import { afterEach, expect, it } from "vitest";
import type { GraphView, HyllaClient } from "@/lib/hylla";
import {
  graphHeadRequestCurrent,
  graphRequestOwner,
  publishGraphView,
} from "./graphRequestOwner";
import { useGraphStore } from "./store";

const saved = useGraphStore.getState();
afterEach(() => useGraphStore.setState(saved, true));

it("publishes a delayed navigation after a healthy poll, but rejects a superseded navigation", async () => {
  useGraphStore.setState(useGraphStore.getInitialState(), true);
  const owner = graphRequestOwner();
  const scope = { Artifact: { artifact_id: "navigation", branch: "main" } };
  const view: GraphView = {
    nodes: [
      {
        id: "navigation@main/next",
        name: "next",
        kind: "function",
        has_children: false,
        enriched: false,
      },
    ],
    edges: [],
    node_total: 1,
    edge_total: 0,
    truncated: false,
    concept_groups: [],
    excluded: {
      nodes: 0,
      nodes_by_kind: {},
      edges_dangling_filtered: 0,
      edges_dangling_unresolved: 0,
    },
  };
  let resolve!: (view: GraphView) => void;
  const delayed = new Promise<GraphView>((done) => {
    resolve = done;
  });
  const api = {
    graphWindowRequest: () => ({ display: delayed, completion: delayed }),
  } as unknown as HyllaClient;
  const publishing = publishGraphView(
    api,
    scope,
    owner,
    Promise.resolve(true),
    { next: "next-window" },
  );
  const pollCurrent = graphHeadRequestCurrent(owner);
  expect(pollCurrent()).toBe(true);
  useGraphStore.setState({
    headSucceededSequence: useGraphStore.getState().headRequestSequence,
  });
  resolve(view);
  await publishing;
  expect(useGraphStore.getState().view).toBe(view);
  expect(useGraphStore.getState().status).toBe("ready");

  let finishOld!: (view: GraphView) => void;
  const old = new Promise<GraphView>((done) => {
    finishOld = done;
  });
  const stale = publishGraphView(
    {
      graphWindowRequest: () => ({ display: old, completion: old }),
    } as unknown as HyllaClient,
    scope,
    owner,
    Promise.resolve(true),
    { next: "old-window" },
  );
  const newest = { ...view, nodes: [{ ...view.nodes[0], name: "newest" }] };
  await publishGraphView(
    {
      graphWindowRequest: () => ({
        display: Promise.resolve(newest),
        completion: Promise.resolve(newest),
      }),
    } as unknown as HyllaClient,
    scope,
    owner,
    Promise.resolve(true),
    { at_id: "navigation@main/next" },
  );
  finishOld(view);
  await stale;
  expect(useGraphStore.getState().view).toBe(newest);
});
