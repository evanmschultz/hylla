/**
 * GraphCanvas — the sigma controller that MUST live under `<SigmaContainer>`
 * (its hooks read the container's Sigma via context). Owns the render loop the
 * spike proved (`spike/GraphSpike.tsx` + `spike/useFa2Layout.ts`), product-ized:
 * load the live graphology model, seed positions, run FA2 in a worker to a fixed
 * settle budget, and wire nav — pan/zoom (sigma-native), click-select →
 * {@link useGraphStore} selection + reducer highlight/dim, hover pick, and
 * `contains`-subtree fold/expand ({@link useFold}).
 *
 * StrictMode (React 19 double-mount, terax-inherited): the FA2 effect builds its
 * OWN supervisor per mount and `kill()`s it on cleanup, so the throwaway first
 * mount leaks no worker — exactly ONE supervisor mutates the graph at steady
 * state (DL-13 worker-kill invariant).
 */

import { useRegisterEvents, useSetSettings, useSigma } from "@react-sigma/core";
import type Graph from "graphology";
import forceAtlas2 from "graphology-layout-forceatlas2";
import FA2Layout from "graphology-layout-forceatlas2/worker";
import { useEffect, useMemo, useRef, useState } from "react";

import { EMPTY_RENDER_STATE, reduceEdge, reduceNode, type RenderState } from "./sigmaSettings";
import { useGraphStore } from "./store";
import type { GraphEdgeAttributes, GraphNodeAttributes, HyllaGraph } from "./toGraphology";
import { useFold } from "./useFold";

/** FA2 settle wall-clock budget (ms): FA2 never converges, so run for a fixed
 * budget then `stop()` — a deterministic-ish resting layout at corpus scale. */
const SETTLE_BUDGET_MS = 4000;

/**
 * Seed sigma-required render coords onto the SEMANTIC model (x/y for sigma+FA2,
 * size by degree so hubs read bigger). `toGraphology` intentionally omits these
 * (positions are a render concern), so seed here via an untyped view — x/y/size
 * are not in `GraphNodeAttributes` by design. Deterministic ring scatter (no
 * `Math.random`) ⇒ identical seed across strict double-mount + refetch.
 *
 * Called from GraphPage's memo BEFORE the graph is handed to `<SigmaContainer
 * graph={…}>`: sigma constructs with this exact instance (no `loadGraph` import
 * step — that re-imports into sigma's default MIXED graph and drops x/y AND
 * collapses our `multi:true` parallel edges).
 */
export function seedLayout(graph: HyllaGraph): void {
  const g = graph as unknown as Graph;
  const n = Math.max(graph.order, 1);
  let i = 0;
  graph.forEachNode((node) => {
    const angle = (i / n) * Math.PI * 2;
    const radius = 0.5 + (i % 97) / 97;
    g.setNodeAttribute(node, "x", Math.cos(angle) * radius);
    g.setNodeAttribute(node, "y", Math.sin(angle) * radius);
    g.setNodeAttribute(node, "size", 2 + Math.min(Math.sqrt(graph.degree(node)), 8));
    i += 1;
  });
}

/** Props — the built graphology model GraphPage memoizes from the live view. */
export interface GraphCanvasProps {
  /** The decl-level model to render; identity changes only on a head-delta refetch. */
  graph: HyllaGraph;
}

/**
 * Sigma controller + a lightweight HUD (counts + selection) that doubles as the
 * acceptance surface (fold counts, rendered/visible, selected id). The HUD is
 * `pointer-events-none` so it never steals canvas pan/zoom/click.
 */
export function GraphCanvas({ graph }: GraphCanvasProps): React.ReactElement {
  const sigma = useSigma();
  const registerEvents = useRegisterEvents();
  const setSettings = useSetSettings();

  const selection = useGraphStore((s) => s.selection);
  const select = useGraphStore((s) => s.select);
  const [hovered, setHovered] = useState<string | null>(null);
  const fold = useFold(graph);

  // Focus neighborhood: the selection, its neighbors, and its incident edge
  // KEYS (reducers get no endpoints — membership is by key). Recomputed only
  // when selection/graph changes, never per frame.
  const { related, relatedEdges } = useMemo(() => {
    const relatedNodes = new Set<string>();
    const edges = new Set<string>();
    if (selection !== null && graph.hasNode(selection)) {
      relatedNodes.add(selection);
      graph.forEachEdge(selection, (edge, _attrs, source, target) => {
        relatedNodes.add(source);
        relatedNodes.add(target);
        edges.add(edge);
      });
    }
    return { related: relatedNodes as ReadonlySet<string>, relatedEdges: edges as ReadonlySet<string> };
  }, [graph, selection]);

  // FA2 worker: own supervisor per mount, killed on cleanup (strict-safe). x/y
  // are pre-seeded (GraphPage memo) so they exist at `start()`.
  useEffect(() => {
    const settings = { ...forceAtlas2.inferSettings(graph), barnesHutOptimize: true };
    const layout = new FA2Layout(graph, { settings });
    layout.start();
    const timer = window.setTimeout(() => layout.stop(), SETTLE_BUDGET_MS);
    return () => {
      window.clearTimeout(timer);
      // kill() (not stop()) terminates the worker — strict-mode's throwaway
      // first mount must leak nothing before the surviving mount's worker runs.
      layout.kill();
    };
  }, [graph]);

  // Reducers close over a REF (not state) so they see live focus/fold without
  // re-installing settings every frame; installed once per sigma instance.
  const stateRef = useRef<RenderState>(EMPTY_RENDER_STATE);
  useEffect(() => {
    setSettings({
      // sigma types `data` as the default `Attributes`; at runtime it IS the
      // Hylla attr shape the model was built with (re-narrowed, never fabricated).
      nodeReducer: (key, data) =>
        reduceNode(key, data as unknown as GraphNodeAttributes, stateRef.current),
      edgeReducer: (key, data) =>
        reduceEdge(key, data as unknown as GraphEdgeAttributes, stateRef.current),
    });
  }, [setSettings]);

  // Push new focus/fold state into the ref + repaint. skipIndexation: attrs the
  // reducers read (color/label/hidden) don't affect spatial indexing.
  useEffect(() => {
    stateRef.current = { selection, related, relatedEdges, hovered, hidden: fold.hidden };
    sigma.refresh({ skipIndexation: true });
  }, [sigma, selection, related, relatedEdges, hovered, fold.hidden]);

  // DEV-only e2e seam (DCE'd from prod — same `import.meta.env.DEV` gate as
  // main.tsx's forced-error): exposes the Sigma instance so Playwright can map a
  // node to viewport coords and drive REAL canvas clicks (no prod surface).
  useEffect(() => {
    if (!import.meta.env.DEV) return;
    (window as unknown as { __hyllaSigma?: unknown }).__hyllaSigma = sigma;
    return () => {
      delete (window as unknown as { __hyllaSigma?: unknown }).__hyllaSigma;
    };
  }, [sigma]);

  // Nav: click = select, click empty = clear, dbl-click = fold toggle (suppress
  // sigma's default zoom), hover = transient pick.
  useEffect(() => {
    registerEvents({
      clickNode: (e) => select(e.node),
      clickStage: () => select(null),
      doubleClickNode: (e) => {
        e.preventSigmaDefault();
        fold.toggle(e.node);
      },
      enterNode: (e) => setHovered(e.node),
      leaveNode: () => setHovered(null),
    });
  }, [registerEvents, select, fold]);

  const visible = graph.order - fold.hiddenCount;
  return (
    <div
      className="pointer-events-none absolute left-3 top-3 rounded-md bg-black/60 px-3 py-2 text-xs text-neutral-200"
      role="status"
      aria-label="Graph status"
      data-testid="graph-hud"
    >
      <p data-testid="graph-rendered-count">rendered: {graph.order}</p>
      <p data-testid="graph-visible-count">visible: {visible}</p>
      <p data-testid="graph-folded-count">folded: {fold.foldedCount}</p>
      <p data-testid="graph-hidden-count">hidden: {fold.hiddenCount}</p>
      <p data-testid="graph-selection">selected: {selection ?? "none"}</p>
    </div>
  );
}
