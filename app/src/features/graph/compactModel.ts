import type { CompactView } from "@/lib/hylla/compactGraph";
import type { GraphEdgeAttributes, GraphNodeAttributes } from "./toGraphology";

type EdgeVisitor = (
  key: string,
  attrs: GraphEdgeAttributes,
  source: string,
  target: string,
) => void;

/** Each incident link slot points to its opposite end with slot ^ 1.
 * A loop contributes two slots to degree, but is visited only once. */
function adjacency({ links, node_total }: CompactView) {
  const start = new Uint32Array(node_total + 1);
  for (const point of links) start[point + 1] += 1;
  for (let i = 0; i < node_total; i += 1) start[i + 1] += start[i];
  const next = start.slice(0, node_total);
  const slots = new Uint32Array(links.length);
  for (let i = 0; i < links.length; i += 1) slots[next[links[i]]++] = i;
  return { start, slots };
}

/** The map can draw from the columns alone. Only a local walk needs the
 * incident edge index; neither operation requires a table of node objects. */
export class CompactGraphModel {
  readonly columns: CompactView;
  private incident?: ReturnType<typeof adjacency>;

  constructor(columns: CompactView) {
    this.columns = columns;
  }

  get order(): number {
    return this.columns.node_total;
  }

  get size(): number {
    return this.columns.edgeKinds.length;
  }

  getAttribute(_key: "droppedEdges"): number {
    const { excluded } = this.columns;
    return (
      excluded.edges_dangling_filtered + excluded.edges_dangling_unresolved
    );
  }

  hasNode(id: string): boolean {
    return this.columns.indexOf(id) !== undefined;
  }

  private point(id: string): number {
    const i = this.columns.indexOf(id);
    if (i === undefined) throw new Error(`Unknown graph node: ${id}`);
    return i;
  }

  getNodeAttribute<K extends keyof GraphNodeAttributes>(
    id: string,
    key: K,
  ): GraphNodeAttributes[K] {
    const i = this.point(id);
    const c = this.columns;
    const value =
      key === "label"
        ? c.nameAt(i)
        : key === "kind"
          ? c.kindNames[c.pointKinds[i]]
          : (c.flags[i] & (key === "enriched" ? 1 : 2)) !== 0;
    return value as GraphNodeAttributes[K];
  }

  getNodeAttributes(id: string): GraphNodeAttributes {
    const i = this.point(id);
    const c = this.columns;
    return {
      label: c.nameAt(i),
      kind: c.kindNames[c.pointKinds[i]],
      enriched: (c.flags[i] & 1) !== 0,
      hasChildren: (c.flags[i] & 2) !== 0,
    };
  }

  private adjacency() {
    this.incident ??= adjacency(this.columns);
    return this.incident;
  }

  degree(id: string): number {
    const i = this.point(id);
    const { start } = this.adjacency();
    return start[i + 1] - start[i];
  }

  private visitSlots(id: string, visit: (slot: number) => void): void {
    const i = this.point(id);
    const { start, slots } = this.adjacency();
    for (let k = start[i]; k < start[i + 1]; k += 1) visit(slots[k]);
  }

  forEachNeighbor(id: string, visit: (neighbor: string) => void): void {
    const seen = new Set<number>();
    this.visitSlots(id, (slot) => {
      const other = this.columns.links[slot ^ 1];
      if (seen.has(other)) return;
      seen.add(other);
      visit(this.columns.idAt(other));
    });
  }

  neighbors(id: string): string[] {
    const neighbors: string[] = [];
    this.forEachNeighbor(id, (neighbor) => neighbors.push(neighbor));
    return neighbors;
  }

  private visitEdge(e: number, visit: EdgeVisitor): void {
    const c = this.columns;
    visit(
      String(e),
      c.edgeTypes[c.edgeKinds[e]],
      c.idAt(c.links[e * 2]),
      c.idAt(c.links[e * 2 + 1]),
    );
  }

  forEachEdge(id: string, visit: EdgeVisitor): void {
    this.visitSlots(id, (slot) => {
      const { links } = this.columns;
      if (slot % 2 === 1 && links[slot] === links[slot - 1]) return;
      this.visitEdge(slot >>> 1, visit);
    });
  }

  forEachOutEdge(id: string, visit: EdgeVisitor): void {
    this.visitSlots(id, (slot) => {
      if (slot % 2 === 0) this.visitEdge(slot >>> 1, visit);
    });
  }

  forEachInEdge(id: string, visit: EdgeVisitor): void {
    this.visitSlots(id, (slot) => {
      if (slot % 2 === 1) this.visitEdge(slot >>> 1, visit);
    });
  }
}
