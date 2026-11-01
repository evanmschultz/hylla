import { HyllaClientError } from "./transport";
import type { EdgeFamily, GraphView } from "./types";

function invalid(): never {
  throw new HyllaClientError("decode", "Invalid compact graph response");
}
function object(value: unknown): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value))
    invalid();
  return value as Record<string, unknown>;
}
function array(value: unknown): unknown[] {
  if (!Array.isArray(value)) invalid();
  return value;
}
function tuple(value: unknown, size: number): unknown[] {
  const row = array(value);
  if (row.length !== size) invalid();
  return row;
}
function text(value: unknown): string {
  if (typeof value !== "string") invalid();
  return value;
}
function flag(value: unknown): boolean {
  if (typeof value !== "boolean") invalid();
  return value;
}
function count(value: unknown): number {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0)
    invalid();
  return value;
}
function at<T>(table: T[], value: unknown): T {
  const index = count(value);
  if (index >= table.length) invalid();
  return table[index];
}

/** Validate unknown transport bytes before exposing the legacy graph shape. */
export function decodeCompactGraph(raw: unknown): GraphView {
  const wire = object(raw);
  const ids = array(wire.ids).map(text);
  if (new Set(ids).size !== ids.length) invalid();
  const relations = array(wire.relations).map((value) => {
    const [family, verb] = tuple(value, 2);
    if (
      family !== "contains" &&
      family !== "depends_on" &&
      family !== "defines_value_of"
    )
      invalid();
    if (family === "depends_on" ? typeof verb !== "string" : verb !== null)
      invalid();
    return {
      edge_family: family as EdgeFamily,
      relation_kind: verb === null ? null : text(verb),
    };
  });
  const nodes = array(wire.nodes).map((value) => {
    const [id, name, kind, children, enriched] = tuple(value, 5);
    return {
      id: at(ids, id),
      name: text(name),
      kind: text(kind),
      has_children: flag(children),
      enriched: flag(enriched),
    };
  });
  if (new Set(nodes.map((node) => node.id)).size !== nodes.length) invalid();
  const edges = array(wire.edges).map((value) => {
    const [from, to, relation] = tuple(value, 3);
    return { from: at(ids, from), to: at(ids, to), ...at(relations, relation) };
  });
  const excluded = object(wire.excluded);
  const nodesByKind = Object.fromEntries(
    Object.entries(object(excluded.nodes_by_kind)).map(([kind, total]) => [
      kind,
      count(total),
    ]),
  );
  const concept_groups = array(wire.concept_groups).map((value) => {
    const group = object(value);
    return {
      concept_id: text(group.concept_id),
      slug: text(group.slug),
      summary: text(group.summary),
      members: array(group.members).map(text),
    };
  });
  const node_total = count(wire.node_total);
  const edge_total = count(wire.edge_total);
  if (node_total !== nodes.length || edge_total !== edges.length) invalid();
  return {
    nodes,
    edges,
    node_total,
    edge_total,
    truncated: flag(wire.truncated),
    concept_groups,
    excluded: {
      nodes: count(excluded.nodes),
      nodes_by_kind: nodesByKind,
      edges_dangling_filtered: count(excluded.edges_dangling_filtered),
      edges_dangling_unresolved: count(excluded.edges_dangling_unresolved),
    },
  };
}
