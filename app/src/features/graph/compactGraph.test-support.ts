import type { GraphView } from "@/lib/hylla";

export const VIEW: GraphView = {
  nodes: [
    {
      id: "big@main/root",
      name: "root",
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

/** Native replies for small maps of isolated points in id order. */
export function graphReplies() {
  const encode = new TextEncoder();
  let serial = 0;
  let token = "";
  let bytes = new Uint8Array(0);
  return {
    open(view: GraphView, snapshot = 1) {
      if (
        view.edge_total ||
        view.edges.length ||
        view.node_total !== view.nodes.length
      )
        throw new Error("Expected isolated points");
      token = `map-${++serial}`;
      const { nodes, node_total: n, excluded, concept_groups } = view;
      const kinds = [...new Set(nodes.map((node) => node.kind))];
      const labels = nodes.flatMap((node) => [
        encode.encode(node.id),
        encode.encode(node.name),
      ]);
      // Zero positions, point kinds, text offsets, flags, then UTF-8 labels.
      const columns = new Uint32Array(5 * n + 1);
      const flags = new Uint8Array(n);
      nodes.forEach((node, i) => {
        columns[2 * n + i] = kinds.indexOf(node.kind);
        flags[i] = Number(node.enriched) + 2 * Number(node.has_children);
      });
      let length = 0;
      for (const [i, label] of labels.entries()) {
        length += label.length;
        columns[3 * n + i + 1] = length;
      }
      bytes = new Uint8Array(columns.byteLength + n + length);
      bytes.set(new Uint8Array(columns.buffer));
      bytes.set(flags, columns.byteLength);
      let start = columns.byteLength + n;
      for (const label of labels) {
        bytes.set(label, start);
        start += label.length;
      }
      return encode.encode(
        JSON.stringify({
          version: 1,
          token,
          snapshot,
          preparation_ms: 1,
          node_total: n,
          edge_total: 0,
          link_count: 0,
          excluded,
          concept_groups,
          kind_names: kinds,
          edge_types: [],
          byte_length: bytes.length,
        }),
      ).buffer;
    },
    part(args: unknown) {
      const request = args as { token: string; offset: number };
      if (request.token !== token || request.offset !== 0)
        throw new Error("Unexpected graph part");
      return bytes.slice().buffer;
    },
  };
}
