import { describe, expect, it } from "vitest";
import { createHyllaClient } from "./client";
import type { GraphViewQuery, Scope } from "./types";

/**
 * Acceptance (2): the TS wire types serialize BYTE-compatible with serde's
 * external tagging — the load-bearing invariant this seam rests on. A drift in
 * `Scope`'s shape silently mis-routes every scoped read, so we pin the exact
 * bytes offline (no backend needed).
 */
describe("serde wire-shape fidelity", () => {
  it("Scope::Corpus serializes to the bare string tag", () => {
    const corpus: Scope = "Corpus";
    expect(JSON.stringify(corpus)).toBe('"Corpus"');
  });

  it("Scope::Artifact serializes external-tagged with the ArtifactRef payload", () => {
    const scope: Scope = { Artifact: { artifact_id: "github.com/me/foo", branch: "main" } };
    expect(JSON.stringify(scope)).toBe(
      '{"Artifact":{"artifact_id":"github.com/me/foo","branch":"main"}}',
    );
  });

  it("GraphViewQuery serializes field-for-field as the Rust DTO expects", () => {
    const query: GraphViewQuery = {
      scope: { Artifact: { artifact_id: "github.com/me/foo", branch: "main" } },
      kinds: ["code.Function"],
      include_communities: false,
    };
    expect(JSON.stringify(query)).toBe(
      '{"scope":{"Artifact":{"artifact_id":"github.com/me/foo","branch":"main"}},' +
        '"kinds":["code.Function"],"include_communities":false}',
    );
  });
});

/**
 * Acceptance (1): the HTTP transport round-trips `graph_head` + `graph_view`
 * against the LIVE devserver. Env-gated on `VITE_HYLLA_FE_API_URL` — a LOUD
 * skip (never a false PASS) when absent, per HYLLA.md §9 "never a binding-less
 * standalone Vite".
 */
const liveUrl = import.meta.env.VITE_HYLLA_FE_API_URL;
if (!liveUrl) {
  console.warn(
    "[hylla client.test] SKIP live HTTP round-trip: set VITE_HYLLA_FE_API_URL " +
      "to the running devserver (e.g. http://127.0.0.1:4952) to exercise it.",
  );
}

describe.skipIf(!liveUrl)("HTTP transport vs live devserver", () => {
  const client = createHyllaClient({
    transport: { kind: "http", baseUrl: liveUrl as string },
  });

  it("graph_head round-trips typed numeric growth-marker fields", async () => {
    const head = await client.graphHead(null);
    expect(typeof head.node_count).toBe("number");
    expect(typeof head.edge_count).toBe("number");
    expect(typeof head.max_snapshot).toBe("number");
    expect(head.node_count).toBeGreaterThanOrEqual(0);
  });

  it("graph_view round-trips nodes/edges with self-consistent totals", async () => {
    const artifacts = await client.listArtifacts();
    // Prefer a real artifact scope; fall back to Corpus if the store is bare.
    const scope: Scope =
      artifacts.length > 0 ? { Artifact: artifacts[0].artifact } : "Corpus";
    const query: GraphViewQuery = { scope, kinds: [], include_communities: false };

    const view = await client.graphView(query);
    expect(Array.isArray(view.nodes)).toBe(true);
    expect(Array.isArray(view.edges)).toBe(true);
    // node_total/edge_total are TRUE drained counts; this method never bounds.
    expect(view.node_total).toBe(view.nodes.length);
    expect(view.edge_total).toBe(view.edges.length);
    expect(view.truncated).toBe(false);
    // GraphNode flattens Node: `core` + `has_children` sit at the same level.
    if (view.nodes.length > 0) {
      const n = view.nodes[0];
      expect(typeof n.core.id).toBe("string");
      expect(typeof n.has_children).toBe("boolean");
    }
  });
});
