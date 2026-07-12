/**
 * Pure (DOM-free) graph-layout logic for the FE graph view: which nodes are
 * visible under the current fold state, which concept community each node
 * belongs to, and where every visible node/edge sits once a force/cluster
 * simulation settles. `GraphCanvas.tsx` is the only caller that touches a
 * `<canvas>`; everything here is plain data in, plain data out, so it can be
 * unit-tested (and reasoned about) without a browser.
 */
import {
  forceCenter,
  forceCollide,
  forceLink,
  forceManyBody,
  forceSimulation,
  forceX,
  forceY,
} from "d3-force";
import { type GraphEdge, type GraphView, edgeLabel } from "../api/types";

/** The `edge_family` discriminator for parent -> child structural
 * containment (SPEC §4.1:672, §6.7.5's block hierarchy). Folding operates
 * over exactly this edge family. */
export const CONTAINS_EDGE_FAMILY = "contains";

/** One node positioned by {@link computeLayout}, carrying only what
 * `GraphCanvas` needs to draw + hit-test it (never the full wire `GraphNode`,
 * so the render path can't accidentally depend on a field the layout step
 * didn't account for). */
export interface LaidOutNode {
  id: string;
  name: string;
  hasChildren: boolean;
  /** Index into the `GraphView.communities` array this node is a member of,
   * or `null` if it belongs to no concept community. */
  communityIndex: number | null;
  x: number;
  y: number;
}

/** One non-containment edge positioned by {@link computeLayout} (the
 * `contains` hierarchy itself is rendered separately, as `NodeTree`'s DOM
 * outline — the canvas never draws `contains` link lines). */
export interface LaidOutLink {
  source: string;
  target: string;
  kind: string;
}

export interface LayoutResult {
  nodes: LaidOutNode[];
  links: LaidOutLink[];
}

/** Maps every node id that is a member of some community to that
 * community's index in `communities`, for {@link computeLayout}'s cluster
 * force and `GraphCanvas`'s per-community coloring. */
export function buildCommunityIndex(
  communities: GraphView["communities"],
): Map<string, number> {
  const index = new Map<string, number>();
  communities.forEach((community, communityIndex) => {
    for (const memberId of community.members) {
      index.set(memberId, communityIndex);
    }
  });
  return index;
}

/**
 * The set of node ids visible under `folded`: every node reachable from a
 * root (a node with no `contains` parent in this view) without crossing
 * INTO a folded node's children. A folded node itself stays visible (so its
 * expand affordance still renders) — only its descendants disappear.
 */
export function visibleNodeIds(
  view: GraphView,
  folded: ReadonlySet<string>,
): Set<string> {
  const childrenOf = new Map<string, string[]>();
  const hasParent = new Set<string>();
  for (const edge of view.edges) {
    if (edge.edge_family !== CONTAINS_EDGE_FAMILY) continue;
    const kids = childrenOf.get(edge.from) ?? [];
    kids.push(edge.to);
    childrenOf.set(edge.from, kids);
    hasParent.add(edge.to);
  }

  const visible = new Set<string>();
  const roots = view.nodes
    .map((n) => n.core.id)
    .filter((id) => !hasParent.has(id));

  const queue = [...roots];
  while (queue.length > 0) {
    const id = queue.shift();
    if (id === undefined || visible.has(id)) continue;
    visible.add(id);
    if (folded.has(id)) continue; // descendants stay hidden
    for (const childId of childrenOf.get(id) ?? []) {
      queue.push(childId);
    }
  }
  return visible;
}

/** Nodes with at least one outgoing `contains` edge in `edges` (mirrors
 * `GraphNode.has_children`, but re-derived from the CURRENTLY visible edge
 * set so a folded/re-expanded view stays consistent). */
function nodesWithChildren(edges: GraphEdge[]): Set<string> {
  const withChildren = new Set<string>();
  for (const edge of edges) {
    if (edge.edge_family === CONTAINS_EDGE_FAMILY) withChildren.add(edge.from);
  }
  return withChildren;
}

interface SimNode extends LaidOutNode {
  vx: number;
  vy: number;
}

/**
 * Runs a d3-force simulation over `view`'s nodes visible under `folded`,
 * clustering nodes that share a concept community around a per-community
 * center (the "concept groups render as visually-distinct communities"
 * acceptance line) and settling the rest via standard repulsion/link/
 * collide forces. Synchronous: ticks the simulation a fixed number of times
 * and returns the final positions, rather than animating — a fold toggle
 * or a fresh fetch recomputes layout as one discrete step.
 */
export function computeLayout(
  view: GraphView,
  folded: ReadonlySet<string>,
  opts: { width: number; height: number } = { width: 960, height: 640 },
): LayoutResult {
  const visible = visibleNodeIds(view, folded);
  const communityOf = buildCommunityIndex(view.communities);
  const communityCount = Math.max(view.communities.length, 1);

  const visibleEdges = view.edges.filter(
    (e) => visible.has(e.from) && visible.has(e.to),
  );
  const withChildren = nodesWithChildren(visibleEdges);

  const centerX = opts.width / 2;
  const centerY = opts.height / 2;
  const clusterRadius = Math.min(opts.width, opts.height) * 0.35;

  /** Deterministic center for community `index`, spread evenly on a ring. */
  const clusterCenter = (index: number): { cx: number; cy: number } => {
    const angle = (2 * Math.PI * index) / communityCount;
    return {
      cx: centerX + clusterRadius * Math.cos(angle),
      cy: centerY + clusterRadius * Math.sin(angle),
    };
  };

  const nodes: SimNode[] = view.nodes
    .filter((n) => visible.has(n.core.id))
    .map((n, i) => {
      const communityIndex = communityOf.get(n.core.id) ?? null;
      const seedAngle = (2 * Math.PI * i) / Math.max(view.nodes.length, 1);
      return {
        id: n.core.id,
        name: n.core.name,
        hasChildren: withChildren.has(n.core.id),
        communityIndex,
        x: centerX + 20 * Math.cos(seedAngle),
        y: centerY + 20 * Math.sin(seedAngle),
        vx: 0,
        vy: 0,
      };
    });

  const links: LaidOutLink[] = visibleEdges
    .filter((e) => e.edge_family !== CONTAINS_EDGE_FAMILY)
    .map((e) => ({ source: e.from, target: e.to, kind: edgeLabel(e) }));

  const nodeById = new Map(nodes.map((n) => [n.id, n]));
  const simLinks = links
    .filter((l) => nodeById.has(l.source) && nodeById.has(l.target))
    .map((l) => ({ ...l }));

  forceSimulation(nodes)
    .force(
      "charge",
      forceManyBody().strength(-40),
    )
    .force(
      "link",
      forceLink<SimNode, (typeof simLinks)[number]>(simLinks)
        .id((n) => n.id)
        .distance(24)
        .strength(0.3),
    )
    .force("collide", forceCollide().radius(10))
    .force("center", forceCenter(centerX, centerY).strength(0.02))
    .force(
      "clusterX",
      forceX<SimNode>((n) =>
        n.communityIndex === null ? centerX : clusterCenter(n.communityIndex).cx,
      ).strength((n: SimNode) => (n.communityIndex === null ? 0.02 : 0.15)),
    )
    .force(
      "clusterY",
      forceY<SimNode>((n) =>
        n.communityIndex === null ? centerY : clusterCenter(n.communityIndex).cy,
      ).strength((n: SimNode) => (n.communityIndex === null ? 0.02 : 0.15)),
    )
    .stop()
    .tick(300);

  return {
    nodes: nodes.map(({ vx: _vx, vy: _vy, ...rest }) => rest),
    links,
  };
}

/** Below this simulation-space scale, `GraphCanvas` draws community cluster
 * labels instead of per-node labels (SPEC "level-of-detail so 1000+ nodes
 * stay readable"). A plain constant rather than a node-count-derived
 * formula: the switch is about legibility at a given zoom, not corpus size. */
export const LOD_NODE_LABEL_MIN_SCALE = 0.6;
