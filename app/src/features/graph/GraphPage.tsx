import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Spinner } from "@/components/ui/spinner";
import { linkRemoved, onLinkRemoved } from "@/lib/remote/linkStatus";
import * as React from "react";
import ArtifactPane from "./ArtifactPane";
import { GraphCanvas } from "./GraphCanvas";
import { IngestLauncher } from "./IngestLauncher";
import { NodeDetailPanel } from "./NodeDetailPanel";
import { useGraphStore } from "./store";
import { buildGraphChunked, type HyllaGraph } from "./toGraphology";
import { type SelectedFoldControl, useFold } from "./useFold";
import { useGraphData } from "./useGraphData";
import { WindowNavigation } from "./WindowNavigation";

export { IngestLauncher };

/**
 * Graph window body: wires the live backend into the {@link useGraphStore} via
 * {@link useGraphData}, and renders the lifecycle surface. FE1c mounts the
 * cosmos.gl renderer ({@link GraphCanvas}) in the ready state; FE1b's summary
 * testids are retained sr-only so the data-layer acceptance stays assertable
 * alongside the live canvas (no second visible HUD — GraphCanvas owns that).
 * GraphBody owns the single fold state for each built graph and passes one
 * selected-node action to both responsive surfaces: GraphCanvas renders it at
 * `md`+, while NodeDetailPanel renders it below `md`, where that full-screen
 * inspector would otherwise occlude the canvas control.
 *
 * NEVER a blank canvas: `empty` → an explicit "ingest first" affordance,
 * `error` → a `[role="alert"]`/`[data-tone="error"]` surface, `loading` → a
 * spinner. The ready state shows the drained totals + the built graph's order/
 * size so the live-growth acceptance is observable in the DOM.
 */
function GraphBody(): React.ReactElement {
  useGraphData();

  const status = useGraphStore((s) => s.status);
  const view = useGraphStore((s) => s.view);
  const head = useGraphStore((s) => s.head);
  const error = useGraphStore((s) => s.error);
  const revision = useGraphStore((s) => s.revision);
  const scope = useGraphStore((s) => s.scope);
  const selection = useGraphStore((s) => s.selection);
  const [rendererReady, setRendererReady] = React.useState(false);
  const markRendererReady = React.useCallback(() => setRendererReady(true), []);

  // Build the graphology model from the current view OFF a single frame: at
  // dogfood scale (~65k nodes) a synchronous `toGraphology` froze the main thread
  // ~20-30s → renderer mount blew the test cap, the first camera move
  // missed its 2s budget, and the concurrent 2s `graph_head` poll body-read was
  // starved past the transport deadline into a false decode error → canvas
  // detach (FE2e). `buildGraphChunked` yields between batches so none of that
  // happens; `graph` stays `null` until it resolves, so the lifecycle below shows
  // the loading Spinner (never a blank canvas, §9) while it builds. GraphCanvas
  // projects the completed semantic model into Cosmos's typed-array inputs.
  // The AbortController cancels a superseded build (new view, or StrictMode's
  // throwaway mount) so a stale graph is never handed to the renderer.
  const [graph, setGraph] = React.useState<HyllaGraph | null>(null);
  const fold = useFold(graph);
  React.useEffect(() => {
    if (!view) {
      setGraph(null);
      return;
    }
    const ac = new AbortController();
    setRendererReady(false);
    setGraph(null); // show the loading Spinner while (re)building this view
    buildGraphChunked(view, ac.signal)
      .then((g) => {
        if (ac.signal.aborted) return;
        setGraph(g);
      })
      .catch((err) => {
        // A superseded build (cleanup abort) is EXPECTED — swallow it; anything
        // else is a real build failure and must surface as an alert, not console.
        if (ac.signal.aborted) return;
        const message = err instanceof Error ? err.message : String(err);
        useGraphStore.getState().setError(`Failed to build graph: ${message}`);
      });
    return () => ac.abort();
  }, [view]);

  const toggleSelectedFold = React.useCallback(() => {
    if (selection !== null) fold.toggle(selection);
  }, [fold.toggle, selection]);
  const selectedFold = React.useMemo<SelectedFoldControl>(() => {
    const canFold =
      graph !== null &&
      selection !== null &&
      graph.hasNode(selection) &&
      graph.getNodeAttribute(selection, "hasChildren");
    return {
      canFold,
      isFolded: fold.isFolded(selection),
      toggle: toggleSelectedFold,
    };
  }, [fold.isFolded, graph, selection, toggleSelectedFold]);
  // Rendered edge count can be < wire `edge_total`: edges whose endpoint was
  // kind-filtered out of the view are dropped + COUNTED (never silent, §1.1.22).
  // Surface both so the summary can't overstate what the model actually holds.
  const droppedEdges = graph?.getAttribute("droppedEdges") ?? 0;

  if (status === "error") {
    return (
      <div className="flex min-h-dvh items-center justify-center p-6">
        <Alert variant="destructive" data-tone="error" className="max-w-md">
          <AlertTitle>Graph unavailable</AlertTitle>
          <AlertDescription>
            {error ?? "Failed to load the graph."}
          </AlertDescription>
        </Alert>
      </div>
    );
  }

  if (status === "empty") {
    // "Ingest a repository" is only the correct affordance when NOTHING is
    // ingested. `scope === "Corpus"` is a user-chosen whole-corpus PROJECTION
    // (ArtifactPane's "Whole corpus" toggle, FE3) that can legitimately land
    // here even on a populated corpus — the decl-level view is a REDUCTION of
    // raw storage counts, not a 1:1 mirror (live-confirmed: a non-zero corpus
    // `graph_stats.node_count` can still yield `graph_view.node_total === 0`
    // for the same scope). Telling the user to re-ingest a corpus that
    // already has data is actively misleading, so the corpus case gets its
    // own honest copy instead of reusing the "nothing ingested" message.
    const isCorpusScope = scope === "Corpus";
    // Bottom padding lifts the message clear of the ingest form, which floats
    // over the bottom of the pane and covered it in a docked pane.
    return (
      <div className="flex min-h-dvh items-center justify-center p-6 pb-24">
        <div
          className="text-center text-body text-muted-foreground"
          role="status"
          data-testid="graph-empty"
        >
          {isCorpusScope ? (
            <>
              <p className="text-section text-foreground">
                No nodes in the whole-corpus view
              </p>
              <p>
                This scope's rendered projection is empty — try an individual
                artifact from the picker.
              </p>
            </>
          ) : (
            <>
              <p className="text-section text-foreground">
                Nothing ingested yet
              </p>
              <p>Ingest a repository below.</p>
            </>
          )}
        </div>
      </div>
    );
  }

  if (status === "idle" || status === "loading" || !view || !graph) {
    return (
      <div
        className="flex min-h-dvh items-center justify-center"
        role="status"
        aria-label="Loading graph"
      >
        <Spinner className="size-6" />
      </div>
    );
  }

  return (
    <div className="relative flex h-dvh w-full overflow-hidden">
      <div
        className="relative h-full min-w-0 flex-1 overflow-hidden"
        data-testid="graph-canvas-root"
      >
        {/* Revision-keyed ownership guarantees destroy(old) before creating the
            replacement cosmos.gl renderer for a head-delta graph instance. */}
        <GraphCanvas
          key={revision}
          graph={graph}
          fold={fold}
          selectedFold={selectedFold}
          onReady={markRendererReady}
        />
        {/* FE1b data-layer acceptance testids retained sr-only (screen-reader +
            Playwright assertable) — the visible HUD lives in GraphCanvas. */}
        <div className="sr-only" data-testid="graph-data-panel">
          <p data-testid="graph-data-summary">
            nodes: {view.node_total} · edges: {view.edge_total} · rendered:{" "}
            {graph.order} · renderer: {rendererReady ? "ready" : "missing"}
          </p>
          <p data-testid="graph-edge-summary">
            rendered edges: {graph.size}/{view.edge_total} (dropped:{" "}
            {droppedEdges})
          </p>
          <p data-testid="graph-head-summary">
            head n/e/snap: {head?.node_count ?? 0}/{head?.edge_count ?? 0}/
            {head?.max_snapshot ?? 0}
          </p>
        </div>
      </div>
      {/* Panel OVERLAYS the canvas (md+ `absolute right-0`), never a width-
          consuming flex dock. WHY (DL-29 FC2, live-proven): docking `md:w-80`
          shrinks the `flex-1` canvas 320px → the renderer re-fits → the just-selected
          node JUMPS ~half the panel width off the click pixel, so the fold
          dblclick's 2nd click (and any select-then-dblclick) misses the node
          → `doubleClickNode` never fires. Overlaying keeps the canvas full-
          width + node coords STABLE across select, so same-pixel fold works;
          the canvas stays full-viewport at rest (fills-viewport acceptance).
          NodeDetailPanel's own `md:static` fills this absolute wrapper; its
          `<md` `fixed inset-0` overlay escapes the wrapper unchanged.
          SCROLL OWNERSHIP (DL-29 FC2 fix-round regression): a `md:static` child
          takes content-driven height, so the panel's own `overflow-y-auto` is
          DEAD (it never overflows itself) and tall detail (edge lists) fell
          below the fold under GraphBody's `overflow-hidden`. The wrapper — NOT
          the panel — carries the md+ scroll: `md:inset-y-0` pins it to the
          viewport height, `md:overflow-y-auto` scrolls the overflowing panel
          in place. Single scrollbar (panel height==content → no inner scroll).
          `<md` unaffected: wrapper is class-less there, panel escapes via
          `fixed`. */}
      <div className="md:absolute md:inset-y-0 md:right-0 md:z-30 md:overflow-y-auto">
        <NodeDetailPanel selectedFold={selectedFold} />
      </div>
    </div>
  );
}

/**
 * Graph window root: the lifecycle body ({@link GraphBody}) plus the always-mounted
 * {@link IngestLauncher} and the {@link ArtifactPane} scope picker (FE3).
 * Both sit OUTSIDE the status branches so they surface over any state (empty /
 * loading / ready) — a picker is useful even before the default scope resolves,
 * and the ingest dialog must reach every lifecycle phase.
 */
export default function GraphPage(): React.ReactElement {
  // The computer removed this phone: no read reaches the graph and no ingest
  // can start, so an error, a picker or an ingest form would each give the
  // wrong reason or an action that only fails. The phone's band says why,
  // once; this says only the effect.
  const removed = React.useSyncExternalStore(onLinkRemoved, linkRemoved);
  if (removed) {
    return (
      <div className="flex min-h-dvh items-center justify-center p-6 text-center">
        <p
          role="status"
          data-testid="graph-off"
          className="text-body text-muted-foreground"
        >
          Graph is off.
        </p>
      </div>
    );
  }
  return (
    <>
      <GraphBody />
      <WindowNavigation />
      <ArtifactPane />
      <IngestLauncher />
    </>
  );
}
