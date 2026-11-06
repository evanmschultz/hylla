// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, expect, it } from "vitest";
import { createHyllaClient } from "./client";
import type { GraphWindowQuery } from "./types";

afterEach(() => {
  clearMocks();
  delete (globalThis as Record<string, unknown>).__TAURI_INTERNALS__;
});

it.each([
  { label: "missing", fields: {} },
  { label: "null", fields: { navigation: null } },
  { label: "malformed", fields: { navigation: {} } },
])("rejects $label graph-window navigation", async ({ fields }) => {
  mockIPC((command) => {
    if (command === "hylla_graph_reads_settings")
      return { registration_lease_ms: 1000, registration_max_inflight: 2 };
    if (command === "hylla_graph_view_register") return null;
    expect(command).toBe("hylla_graph_window");
    return {
      graph: {
        ids: [],
        relations: [],
        nodes: [],
        edges: [],
        node_total: 0,
        edge_total: 0,
        truncated: false,
        concept_groups: [],
        excluded: {
          nodes: 0,
          nodes_by_kind: {},
          edges_dangling_filtered: 0,
          edges_dangling_unresolved: 0,
        },
      },
      ...fields,
    };
  });
  const request = createHyllaClient({ transport: { kind: "tauri" } })
    .graphWindowRequest!({
    scope: "Corpus",
    kinds: [],
    position: "first",
    edge_after: null,
    edge_class: "drawn",
  });
  await Promise.all(
    [request.display, request.completion].map((result) =>
      expect(result).rejects.toMatchObject({
        kind: "decode",
        message: "Invalid graph-window navigation",
      }),
    ),
  );
});

it("registers the real client window request and keeps crossing identities out of drawn edges", async () => {
  const calls: string[] = [];
  const query: GraphWindowQuery = {
    scope: "Corpus",
    kinds: [],
    position: { window: "revision-window" },
    edge_after: null,
    edge_class: "crossing",
  };
  mockIPC((command, args) => {
    calls.push(command);
    if (command === "hylla_graph_reads_settings")
      return { registration_lease_ms: 1000, registration_max_inflight: 2 };
    if (command === "hylla_graph_view_register") return null;
    expect(command).toBe("hylla_graph_window");
    expect(args).toMatchObject({ query, requestId: expect.any(String) });
    return {
      graph: {
        ids: ["fixture@main/a", "fixture@main/b"],
        relations: [["depends_on", "calls"]],
        nodes: [[0, "a", "function", false, false]],
        edges: [[0, 1, 0]],
        node_total: 1,
        edge_total: 1,
        truncated: false,
        concept_groups: [],
        excluded: {
          nodes: 0,
          nodes_by_kind: {},
          edges_dangling_filtered: 0,
          edges_dangling_unresolved: 0,
        },
      },
      navigation: {
        window: "revision-window",
        next: "next-window",
        edge_next: null,
        edge_class: "crossing",
        window_size: { nodes: 1 },
        counts: {
          raw_nodes: 2,
          included_nodes: 2,
          excluded_by_kind: {},
          drawn_edges: 0,
          crossing_edges: 1,
          filtered_edges: 0,
          unresolved_edges: 0,
        },
      },
    };
  });
  const request = createHyllaClient({ transport: { kind: "tauri" } })
    .graphWindowRequest!(query);
  const view = await request.display;
  expect(await request.completion).toBe(view);
  expect(calls).toEqual([
    "hylla_graph_reads_settings",
    "hylla_graph_view_register",
    "hylla_graph_window",
  ]);
  expect(view.nodes.map((node) => node.id)).toEqual(["fixture@main/a"]);
  expect(view.edges).toEqual([]);
  expect(view.inspection_edges).toEqual([
    {
      from: "fixture@main/a",
      to: "fixture@main/b",
      edge_family: "depends_on",
      relation_kind: "calls",
    },
  ]);
  expect(view.navigation?.next).toBe("next-window");
});
