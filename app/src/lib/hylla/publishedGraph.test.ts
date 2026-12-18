// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, expect, it } from "vitest";
import { createHyllaClient } from "./client";

afterEach(() => clearMocks());

it("polls the publication marker, not open rows awaiting publication", async () => {
  const scope = { Artifact: { artifact_id: "code", branch: "main" } };
  const published = { node_count: 1, edge_count: 0, max_snapshot: 1_000_000 };
  const candidate = { node_count: 2, edge_count: 1, max_snapshot: 2_000_000 };
  let current = published;
  mockIPC((command) => {
    if (command === "hylla_graph_published") return current;
    if (command === "hylla_graph_head") return candidate;
    throw new Error(command);
  });
  const client = createHyllaClient({ transport: { kind: "tauri" } });
  expect(await client.graphHead(scope)).toEqual(published);
  current = candidate;
  expect(await client.graphHead(scope)).toEqual(candidate);
});
