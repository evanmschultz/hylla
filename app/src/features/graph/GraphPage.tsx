import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import {
  GraphLayoutChoice,
  type GraphPaneLayout,
} from "@/features/flow/GraphLayoutChoice";
import { linkRemoved, onLinkRemoved } from "@/lib/remote/linkStatus";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import * as React from "react";
import ArtifactPane from "./ArtifactPane";
import { CodeFlowPane } from "./CodeFlowPane";
import { GraphShell } from "./GraphBar";
import { GraphCanvas } from "./GraphCanvas";
import {
  InHost,
  useContainerLayout,
  useGraphBar,
  useGraphHosts,
  useGraphLayout,
  useGraphPresent,
} from "./graphLayout";
import { IngestLauncher } from "./IngestLauncher";
import { type GoIn, NodeDetailPanel } from "./NodeDetailPanel";
import { PackagesSwitch } from "./PackagesSwitch";
import { SearchPane } from "./SearchPane";
import { detailPanelShown } from "./stage";
import { type GraphRead, useGraphStore } from "./store";
import { buildGraphChunked, type HyllaGraph } from "./toGraphology";
import { type SelectedFoldControl, useFold } from "./useFold";
import { useGraphData } from "./useGraphData";
import { useGraphPackages, useGraphPaneLayout } from "./useGraphPaneLayout";

/** The fold acts on the map, which the flow layout does not draw. */
const NO_FOLD: SelectedFoldControl = {
  canFold: false,
  isFolded: false,
  toggle: () => {},
};

export { IngestLauncher };

/** How often a screen reader hears the count of a slow read again. */
const ANNOUNCE_EVERY_S = 30;

/** How long a read runs before the page says so: a quicker one says nothing. */
const NOTICE_AFTER_MS = 2_000;

/** The ms the running read has been waited on, counted each second, or
 * `null` when none runs. */
function useReadAge(read: GraphRead | null): number | null {
  const [now, setNow] = React.useState(() => Date.now());
  const running = read !== null;
  React.useEffect(() => {
    if (!running) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [running]);
  return read === null ? null : Math.max(0, now - read.since);
}

/** The page's line for reads: what it shows, what a screen reader hears, and
 * whether it offers Retry. */
interface ReadNotice {
  shown: string;
  spoken: string;
  retry: boolean;
}

/**
 * The running read's words, once it has run {@link NOTICE_AFTER_MS}:
 * "Refreshing…" while a shown view is read again, "Still loading (n s)" once
 * its wait has run out, or "Waiting for an earlier read to end (n s)" while
 * an earlier read holds it back. Over a shown view an overdue read says its
 * overdue words first, and a refresh given up says so, with Retry. The seconds
 * count on screen; a screen reader hears the line when it starts, then at
 * most every {@link ANNOUNCE_EVERY_S} s, and overdue or given-up words once.
 */
function useReadNotice(): ReadNotice | null {
  const read = useGraphStore((s) => s.read);
  const refreshing = useGraphStore((s) => s.status === "ready");
  const givenUp = useGraphStore((s) => s.givenUp);
  const age = useReadAge(read);
  if (refreshing && givenUp !== null && read === null)
    return { shown: givenUp, spoken: givenUp, retry: true };
  if (read === null || age === null || age < NOTICE_AFTER_MS) return null;
  if (!read.stalled) {
    return refreshing
      ? { shown: "Refreshing…", spoken: "Refreshing…", retry: false }
      : null;
  }
  const seconds = Math.floor(age / 1000);
  const heard = Math.floor(seconds / ANNOUNCE_EVERY_S) * ANNOUNCE_EVERY_S;
  const words = read.waiting
    ? "Waiting for an earlier read to end"
    : "Still loading";
  const count = `${words} (${seconds} s)`;
  if (refreshing && read.overdue !== undefined)
    return {
      shown: `${read.overdue} ${count}`,
      spoken: read.overdue,
      retry: false,
    };
  return {
    shown: count,
    spoken: heard === 0 ? words : `${words} (${heard} s)`,
    retry: false,
  };
}

/** The running read's line as the page shows it; {@link ReadAnnouncer}
 * speaks it. */
function ReadLine({
  className,
}: {
  className?: string;
}): React.ReactElement | null {
  const notice = useReadNotice();
  if (notice === null) return null;
  return (
    <div className={className}>
      <p
        aria-hidden="true"
        data-testid="graph-read-status"
        className="text-body text-muted-foreground"
      >
        {notice.shown}
      </p>
      {notice.retry && (
        <Button
          variant="outline"
          size="sm"
          className="pointer-events-auto mt-1"
          onClick={() => useGraphStore.getState().retry()}
        >
          Retry
        </Button>
      )}
    </div>
  );
}

/** The page's one status region for reads, mounted for the page's life so a
 * screen reader hears each change of its text. */
function ReadAnnouncer(): React.ReactElement {
  const notice = useReadNotice();
  return (
    <p
      role="status"
      aria-live="polite"
      className="sr-only"
      data-testid="graph-read-announcer"
    >
      {notice?.spoken ?? ""}
    </p>
  );
}

/**
 * Graph window body: wires the live backend into the {@link useGraphStore} via
 * {@link useGraphData}, and renders the lifecycle surface. FE1c mounts the
 * cosmos.gl renderer ({@link GraphCanvas}) in the ready state; FE1b's summary
 * testids are retained sr-only so the data-layer acceptance stays assertable
 * alongside the live canvas (no second visible HUD — GraphCanvas owns that).
 * GraphBody owns the single fold state for each built graph and passes one
 * selected-node action to both surfaces: GraphCanvas renders it in the wide
 * band's docked column, while NodeDetailPanel renders it where the info box
 * is a sheet.
 *
 * NEVER a blank canvas: `empty` → an explicit "ingest first" affordance,
 * `error` → a `[role="alert"]`/`[data-tone="error"]` surface, `loading` → a
 * spinner. The ready state shows the drained totals + the built graph's order/
 * size so the live-growth acceptance is observable in the DOM.
 *
 * The flow layout shows the flow and the info box whatever the map's status
 * is: the flow reads one node's calls and needs no map.
 */
function GraphBody({
  paneLayout,
  kind,
  focus,
}: {
  paneLayout: GraphPaneLayout;
  kind: string | null;
  focus: React.RefObject<((id: string) => boolean) | null>;
}): React.ReactElement {
  const layout = useGraphLayout();
  const bar = useGraphBar();

  const status = useGraphStore((s) => s.status);
  const view = useGraphStore((s) => s.view);
  const timing = useGraphStore((s) => s.timing);
  const head = useGraphStore((s) => s.head);
  const error = useGraphStore((s) => s.error);
  const retryable = useGraphStore((s) => s.retryable);
  // While a read runs, a Retry would start none: the button only hides the
  // alert, and says so.
  const readRunning = useGraphStore((s) => s.read !== null);
  const revision = useGraphStore((s) => s.revision);
  const scope = useGraphStore((s) => s.scope);
  const selection = useGraphStore((s) => s.selection);
  // The bar's boxes the graph fills count it gone only with no graph at all,
  // never while a newer view rebuilds it.
  useGraphPresent(view !== null && status !== "empty" && status !== "error");
  const [rendererReady, setRendererReady] = React.useState(false);
  const markRendererReady = React.useCallback(() => setRendererReady(true), []);
  const markUnavailable = React.useCallback(() => setRendererReady(false), []);
  // Back on the map a new canvas mounts, and it says when it is ready.
  React.useEffect(() => {
    if (paneLayout === "flow") setRendererReady(false);
  }, [paneLayout]);
  const framed = useGraphHosts() !== null;
  /** The flow's way in to its selected box, for the info box's Go in. */
  const [goIn, setGoIn] = React.useState<GoIn | null>(null);
  /** The kinds of the drawn flow's nodes, for the search's kind filter. */
  const [flowKinds, setFlowKinds] = React.useState<readonly string[]>([]);
  /** The node's info box, set while it is mounted. The canvas reads it as a
   * ref, so it measures a box mounted in the same commit as its selection. */
  const sheetRef = React.useRef<HTMLElement | null>(null);
  const canvasRootRef = React.useRef<HTMLDivElement | null>(null);
  const flowRootRef = React.useRef<HTMLDivElement | null>(null);
  /** Where focus goes when the info box closes over the flow: its drawing,
   * or the flow's frame while no drawing is shown. */
  const flowElement = React.useCallback(
    (): HTMLElement | null =>
      flowRootRef.current?.querySelector<HTMLElement>("section.flow-surface") ??
      flowRootRef.current,
    [],
  );
  /** Where focus goes when the info box closes with focus inside it. */
  const canvasElement = React.useCallback(
    (): HTMLElement | null =>
      canvasRootRef.current?.querySelector<HTMLElement>(
        '[role="application"]',
      ) ?? null,
    [],
  );

  // Build the graphology model from the current view OFF a single frame: at
  // dogfood scale (~65k nodes) a synchronous `toGraphology` froze the main thread
  // ~20-30s → renderer mount blew the test cap, the first camera move
  // missed its 2s budget, and the concurrent 2s `graph_head` poll body-read was
  // starved past the transport deadline into a false decode error → canvas
  // detach (FE2e). `buildGraphChunked` yields between batches so none of that
  // happens; `graph` stays `null` until it resolves, so the lifecycle below shows
  // the loading Spinner (never a blank canvas) while it builds. GraphCanvas
  // projects the completed semantic model into Cosmos's typed-array inputs.
  // The AbortController cancels a superseded build (new view, or StrictMode's
  // throwaway mount) so a stale graph is never handed to the renderer.
  // A new revision must never mount the previous model while its own builds.
  const [built, setGraph] = React.useState<{
    view: typeof view;
    graph: HyllaGraph;
  } | null>(null);
  const graph = built?.view === view ? built.graph : null;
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
        setGraph({ view, graph: g });
      })
      .catch((err) => {
        // A superseded build (cleanup abort) is EXPECTED — swallow it; anything
        // else is a real build failure and must surface as an alert, not console.
        if (ac.signal.aborted) return;
        const message = err instanceof Error ? err.message : String(err);
        useGraphStore
          .getState()
          .setError(`Failed to build graph: ${message}`, true);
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
  // kind-filtered out of the view are dropped + COUNTED (never silent).
  // Surface both so the summary can't overstate what the model actually holds.
  const droppedEdges = graph?.getAttribute("droppedEdges") ?? 0;

  if (paneLayout === "flow") {
    // The flow is a drawing of boxes a person clicks, so the info box never
    // lies over it: it takes a room of its own beside the flow (below it where
    // it is a sheet). The flow keeps its camera when the room opens, unless
    // the selected box would be cut off: then the least move shows it whole.
    // The panel places itself over this frame's edge, which is where the
    // room is.
    // A closed box leaves no room. The phone's sheet is 45% high; the narrow
    // band's is at most that, and the room is kept at 45% so the drawing does
    // not refit while the detail loads.
    const room = !detailPanelShown(selection)
      ? "none"
      : layout.sheet
        ? "bottom"
        : "side";
    const roomClass =
      room === "side"
        ? "h-full w-80 shrink-0"
        : room === "bottom"
          ? "h-[45%] w-full shrink-0"
          : "";
    return (
      <div
        className={`relative flex h-full w-full overflow-hidden ${
          layout.sheet ? "flex-col" : "flex-row"
        }`}
        data-testid="graph-flow-frame"
        data-detail-room={room}
      >
        <div
          ref={flowRootRef}
          tabIndex={-1}
          className="relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden"
          data-testid="graph-flow-root"
        >
          <CodeFlowPane
            touch={layout.band === "phone" || isPhoneBuild()}
            room={room === "none" ? null : room}
            onGoInChange={setGoIn}
            onKindsChange={setFlowKinds}
          />
        </div>
        {/* The map's search sits in the canvas; with no canvas the flow
            draws it, so a node can be picked here. */}
        <InHost part="search">
          <SearchPane inBar={framed} flowKinds={flowKinds} />
        </InHost>
        <div className={roomClass} data-testid="graph-flow-detail-room">
          <NodeDetailPanel
            selectedFold={NO_FOLD}
            returnFocusTo={flowElement}
            flow
            goIn={goIn}
          />
        </div>
      </div>
    );
  }

  if (status === "error") {
    return (
      <div className="flex h-full items-center justify-center p-6">
        <Alert variant="destructive" data-tone="error" className="max-w-md">
          <AlertTitle>Graph unavailable</AlertTitle>
          <AlertDescription>
            {error ?? "Failed to load the graph."}
          </AlertDescription>
          <ReadLine className="mt-2" />
          {retryable && (
            <div className="mt-3">
              {readRunning ? (
                <Button
                  variant="outline"
                  onClick={() => useGraphStore.getState().hide()}
                >
                  Hide
                </Button>
              ) : (
                <Button
                  variant="outline"
                  onClick={() => useGraphStore.getState().retry()}
                >
                  Retry
                </Button>
              )}
            </div>
          )}
        </Alert>
      </div>
    );
  }

  if (status === "empty") {
    // "Ingest a repository" is only the correct affordance when NOTHING is
    // ingested. `scope === "Corpus"` is a user-chosen whole-corpus PROJECTION
    // (ArtifactPane's "Whole corpus" toggle) that can legitimately land
    // here even on a populated corpus — the decl-level view is a REDUCTION of
    // raw storage counts, not a 1:1 mirror (live-confirmed: a non-zero corpus
    // `graph_stats.node_count` can still yield `graph_view.node_total === 0`
    // for the same scope). Telling the user to re-ingest a corpus that
    // already has data is actively misleading, so the corpus case gets its
    // own honest copy, which names the way back: an artifact from the picker,
    // opened from here where the picker sits behind the bar.
    const isCorpusScope = scope === "Corpus";
    return (
      <div className="flex h-full items-center justify-center p-6">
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
              <p data-testid="graph-empty-corpus-next">
                {layout.bar
                  ? "Pick an artifact under Artifacts in the bar above."
                  : "Pick an artifact under Artifacts in the column at the left."}
              </p>
              {layout.bar && (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="mt-2"
                  onClick={() => bar.setOpen("artifacts")}
                  data-testid="graph-empty-show-artifacts"
                >
                  Show artifacts
                </Button>
              )}
            </>
          ) : (
            <>
              <p className="text-section text-foreground">
                Nothing ingested yet
              </p>
              <p>
                {layout.bar
                  ? "Ingest a repository from the bar above."
                  : "Ingest a repository from the column at the left."}
              </p>
            </>
          )}
        </div>
      </div>
    );
  }

  if (status === "idle" || status === "loading" || !view || !graph) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-3">
        <div role="status" aria-label="Loading graph">
          <Spinner className="size-6" />
        </div>
        <ReadLine />
      </div>
    );
  }

  return (
    <div className="relative flex h-full w-full overflow-hidden">
      <div
        ref={canvasRootRef}
        className="relative h-full min-w-0 flex-1 overflow-hidden"
        data-testid="graph-canvas-root"
      >
        {/* Revision-keyed ownership guarantees destroy(old) before creating the
            replacement cosmos.gl renderer for a head-delta graph instance. */}
        <GraphCanvas
          key={revision}
          timing={timing}
          preparationMs={"compact" in view ? view.preparationMs : undefined}
          graph={graph}
          fold={fold}
          selectedFold={selectedFold}
          onReady={markRendererReady}
          onUnavailable={markUnavailable}
          kind={kind}
          searchFocus={focus}
          sheet={sheetRef}
        />
        {/* A background refetch keeps the canvas, also when it is overdue or
            given up: only this line says so. */}
        <ReadLine className="pointer-events-none absolute top-3 left-1/2 z-20 -translate-x-1/2 rounded-md border bg-card px-3 py-1" />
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
      {/* The info box OVERLAYS the canvas, never a width-consuming dock: a
          dock would shrink the canvas, the renderer would refit, and the node
          just clicked would jump from under the pointer, so the second click
          that pins it would miss. It sits in this box, so it is never taller
          than the graph. */}
      <NodeDetailPanel
        selectedFold={selectedFold}
        sheetRef={sheetRef}
        returnFocusTo={canvasElement}
      />
    </div>
  );
}

/**
 * The map's reader. The frame mounts it once the packages choice is known, so
 * the first read of the view asks with that choice: one heavy read on load.
 */
function GraphReader(): null {
  useGraphData();
  return null;
}

/**
 * The graph's frame: it measures its own container and lays the graph out by
 * it ({@link useContainerLayout}), never by the window.
 */
function GraphFrame(): React.ReactElement {
  const rootRef = React.useRef<HTMLDivElement | null>(null);
  const layout = useContainerLayout(rootRef);
  const [paneLayout, setPaneLayout, layoutKnown] = useGraphPaneLayout();
  const [packages, setPackages, packagesKnown] = useGraphPackages();
  const [kind, setKind] = React.useState<string | null>(null);
  const focus = React.useRef<((id: string) => boolean) | null>(null);
  React.useEffect(() => {
    useGraphStore.getState().setFlowShown(paneLayout === "flow");
    return () => useGraphStore.getState().setFlowShown(false);
  }, [paneLayout]);
  // A layout effect: it runs before the reader's first effect in the same
  // commit, so that first read already carries the choice.
  React.useLayoutEffect(() => {
    useGraphStore.getState().setIncludePackages(packages === "shown");
  }, [packages]);
  const touch = layout.band === "phone" || isPhoneBuild();
  return (
    <GraphShell
      layout={layout}
      rootRef={rootRef}
      flow={paneLayout === "flow"}
      layoutChoice={
        <>
          <GraphLayoutChoice
            value={paneLayout}
            onChange={setPaneLayout}
            touch={touch}
          />
          {/* Packages are drawn on the map only: the flow has no use for it. */}
          {paneLayout !== "flow" && (
            <PackagesSwitch
              value={packages}
              onChange={setPackages}
              touch={touch}
            />
          )}
        </>
      }
    >
      {packagesKnown && <GraphReader />}
      {/* Neither layout is drawn for the fallback while the kept one is read,
          so a kept Flow never starts the map's surface first. */}
      {layoutKnown && paneLayout !== "flow" && (
        <InHost part="search">
          <SearchPane
            inBar
            focusNode={(id) => focus.current?.(id) ?? false}
            onKindChange={setKind}
          />
          <Button
            variant="outline"
            aria-label="Reload graph"
            onClick={() => useGraphStore.getState().retry()}
          >
            ↻
          </Button>
        </InHost>
      )}
      {layoutKnown && (
        <GraphBody paneLayout={paneLayout} kind={kind} focus={focus} />
      )}
      <ReadAnnouncer />
      <ArtifactPane />
      <IngestLauncher />
    </GraphShell>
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
  return <GraphFrame />;
}
