import "@react-sigma/core/lib/style.css";

import { SigmaContainer } from "@react-sigma/core";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { createHyllaClient, type HyllaClient } from "@/lib/hylla";
import * as React from "react";
import Sigma from "sigma";

import type Graph from "graphology";

import { guardTrust } from "../trust/gate";
import { TrustDialog } from "../trust/TrustDialog";
import ArtifactPane from "./ArtifactPane";
import { GraphCanvas, seedLayout } from "./GraphCanvas";
import { NodeDetailPanel } from "./NodeDetailPanel";
import { SearchPane } from "./SearchPane";
import { baseSigmaSettings, SIGMA_CANVAS_STYLE } from "./sigmaSettings";
import { useGraphStore } from "./store";
import { buildGraphChunked, type HyllaGraph } from "./toGraphology";
import { useGraphData } from "./useGraphData";

/** Trailing path segment → artifact id (basename); trailing slashes stripped. */
function basename(p: string): string {
  const parts = p.replace(/\/+$/, "").split("/");
  return parts[parts.length - 1] || p;
}

/**
 * Trust-gated ingest affordance (DL-26 R3) — a compact repo-path launcher wired
 * through {@link guardTrust} so an `"unknown"` location raises the {@link TrustDialog}
 * BEFORE any `/ingest` call. Fixed-position so it is reachable over every graph
 * lifecycle state (empty AND the live canvas). Errors (deny / trust-check /
 * ingest failure) surface as a `[role="alert"]`/`[data-tone="error"]`, never
 * console-only (HYLLA.md §9).
 */
function IngestLauncher(): React.ReactElement {
  // ONE client for the launcher's lifetime (trust + ingest wire). `useGraphData`
  // owns its own — a second here is harmless (both are stateless transports).
  const clientRef = React.useRef<HyllaClient | null>(null);
  clientRef.current ??= createHyllaClient();
  const client = clientRef.current;

  const [repo, setRepo] = React.useState("");
  const [error, setError] = React.useState<string | null>(null);
  const [status, setStatus] = React.useState<string | null>(null);
  const [busy, setBusy] = React.useState(false);

  const submit = React.useCallback(
    async (e: React.FormEvent) => {
      e.preventDefault();
      const path = repo.trim();
      if (!path) return;
      setError(null);
      setStatus(null);
      await guardTrust({
        client,
        path,
        kind: "repo",
        warnings: [],
        // Guarded action — only ever runs once the path is trusted / granted.
        run: async () => {
          setBusy(true);
          try {
            const summary = await client.ingestStart({
              repo: path,
              artifact: { artifact_id: basename(path), branch: "main" },
              version: "0.0.0",
            });
            setStatus(`Ingested ${summary.nodes_written} nodes from ${path}.`);
          } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
          } finally {
            setBusy(false);
          }
        },
        onDeny: () => setError(`Ingest denied — ${path} is not a trusted location.`),
        onError: (message) => setError(message),
      });
    },
    [client, repo],
  );

  return (
    <div className="fixed bottom-4 left-4 z-40 flex w-[calc(100%-2rem)] max-w-sm flex-col gap-2">
      <form onSubmit={submit} className="flex gap-2" aria-label="Ingest a repository">
        <Input
          value={repo}
          onChange={(e) => setRepo(e.target.value)}
          placeholder="/path/to/repo"
          aria-label="Repository path to ingest"
          data-testid="ingest-repo-input"
          disabled={busy}
        />
        <Button type="submit" disabled={busy || repo.trim() === ""} data-testid="ingest-submit">
          Ingest
        </Button>
      </form>
      {status && (
        <p className="rounded-md bg-muted px-2 py-1 text-xs" role="status" data-testid="ingest-status">
          {status}
        </p>
      )}
      {error && (
        <Alert variant="destructive" data-tone="error" data-testid="ingest-error">
          <AlertTitle>Ingest blocked</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}
      <TrustDialog client={client} onError={setError} />
    </div>
  );
}

/**
 * Graph window body: wires the live backend into the {@link useGraphStore} via
 * {@link useGraphData}, and renders the lifecycle surface. FE1c mounts the
 * Sigma renderer ({@link GraphCanvas}) in the ready state; FE1b's summary
 * testids are retained sr-only so the data-layer acceptance stays assertable
 * alongside the live canvas (no second visible HUD — GraphCanvas owns that).
 * FE1d mounts {@link NodeDetailPanel} as a flex sibling of the canvas `<main>`
 * (not inside it) so its `md:` docked width claims real layout space instead
 * of overlapping the canvas — see that component's doc for the responsive
 * overlay/dock shape.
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

  // Build the graphology model from the current view OFF a single frame: at
  // dogfood scale (~65k nodes) a synchronous `toGraphology` froze the main thread
  // ~20-30s → SigmaContainer mount blew the test cap, the first camera move
  // missed its 2s budget, and the concurrent 2s `graph_head` poll body-read was
  // starved past the transport deadline into a false decode error → canvas
  // detach (FE2e). `buildGraphChunked` yields between batches so none of that
  // happens; `graph` stays `null` until it resolves, so the lifecycle below shows
  // the loading Spinner (never a blank canvas, §9) while it builds. Seeding FA2
  // start positions happens on the fresh instance BEFORE it reaches
  // SigmaContainer (sigma constructs with this exact graph — no lossy re-import).
  // The AbortController cancels a superseded build (new view, or StrictMode's
  // throwaway mount) so a stale graph is never handed to the renderer.
  const [graph, setGraph] = React.useState<HyllaGraph | null>(null);
  React.useEffect(() => {
    if (!view) {
      setGraph(null);
      return;
    }
    const ac = new AbortController();
    setGraph(null); // show the loading Spinner while (re)building this view
    buildGraphChunked(view, ac.signal)
      .then((g) => {
        if (ac.signal.aborted) return;
        seedLayout(g);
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
  // Sigma referenced to keep it in the 'graph' chunk (FE1a split); FE1c mounts it.
  const rendererReady = typeof Sigma === "function";
  // Rendered edge count can be < wire `edge_total`: edges whose endpoint was
  // kind-filtered out of the view are dropped + COUNTED (never silent, §1.1.22).
  // Surface both so the summary can't overstate what the model actually holds.
  const droppedEdges = graph?.getAttribute("droppedEdges") ?? 0;

  if (status === "error") {
    return (
      <div className="flex min-h-dvh items-center justify-center p-6">
        <Alert variant="destructive" data-tone="error" className="max-w-md">
          <AlertTitle>Graph unavailable</AlertTitle>
          <AlertDescription>{error ?? "Failed to load the graph."}</AlertDescription>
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
    return (
      <main className="flex min-h-dvh items-center justify-center p-6">
        <div
          className="text-center text-sm text-muted-foreground"
          role="status"
          data-testid="graph-empty"
        >
          {isCorpusScope ? (
            <>
              <p className="font-medium text-foreground">No nodes in the whole-corpus view</p>
              <p>This scope's rendered projection is empty — try an individual artifact from the picker.</p>
            </>
          ) : (
            <>
              <p className="font-medium text-foreground">Nothing ingested yet</p>
              <p>Ingest a repository to populate the graph.</p>
            </>
          )}
        </div>
      </main>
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
      <main
        className="relative h-full min-w-0 flex-1 overflow-hidden"
        data-testid="graph-canvas-root"
      >
        {/* Keyed by the store refetch `revision` so a head-delta refetch (new
            graphology instance) REMOUNTS this subtree wholesale — a clean
            unmount(kill)→mount(new Sigma) ordering. WITHOUT the key react-sigma
            recreates the Sigma in place and GraphCanvas's `sigma.refresh()`
            effect races the `kill()` that empties `nodePrograms` → `no program
            for node type "circle"` crash → GraphErrorBoundary (DL-29 FC1/FC3).
            TRADE-OFF (orch-noted): the full remount discards the settled FA2
            layout and re-seeds/re-settles from scratch each head-delta refetch.
            Acceptable now (correctness/crash-avoidance > layout continuity); an
            incremental-graph-update path that preserves FA2 state across refetch
            is a later perf unit if refetch cadence bites at corpus scale. */}
        <SigmaContainer
          key={revision}
          graph={graph as unknown as Graph}
          settings={baseSigmaSettings()}
          style={SIGMA_CANVAS_STYLE}
        >
          <GraphCanvas graph={graph} />
          {/* Search pane lives INSIDE SigmaContainer so it can `useSigma()` to
              fly the camera to a clicked hit (same context GraphCanvas reads).
              Remounts with this keyed subtree on refetch (query resets) — see
              SearchPane's doc for why that is the consistent behavior. */}
          <SearchPane />
        </SigmaContainer>
        {/* FE1b data-layer acceptance testids retained sr-only (screen-reader +
            Playwright assertable) — the visible HUD lives in GraphCanvas. */}
        <div className="sr-only" data-testid="graph-data-panel">
          <p data-testid="graph-data-summary">
            nodes: {view.node_total} · edges: {view.edge_total} · rendered:{" "}
            {graph.order} · renderer: {rendererReady ? "ready" : "missing"}
          </p>
          <p data-testid="graph-edge-summary">
            rendered edges: {graph.size}/{view.edge_total} (dropped: {droppedEdges})
          </p>
          <p data-testid="graph-head-summary">
            head n/e/snap: {head?.node_count ?? 0}/{head?.edge_count ?? 0}/
            {head?.max_snapshot ?? 0}
          </p>
        </div>
      </main>
      {/* Panel OVERLAYS the canvas (md+ `absolute right-0`), never a width-
          consuming flex dock. WHY (DL-29 FC2, live-proven): docking `md:w-80`
          shrinks the `flex-1` canvas 320px → sigma re-fits → the just-selected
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
          `fixed`. Panel component untouched (out of FE1cX allowlist). */}
      <div className="md:absolute md:inset-y-0 md:right-0 md:z-30 md:overflow-y-auto">
        <NodeDetailPanel />
      </div>
    </div>
  );
}

/**
 * Graph window root: the lifecycle body ({@link GraphBody}) plus the always-mounted
 * trust-gated {@link IngestLauncher} and the {@link ArtifactPane} scope picker (FE3).
 * Both sit OUTSIDE the status branches so they surface over any state (empty /
 * loading / ready) — a picker is useful even before the default scope resolves,
 * and the ingest dialog must reach every lifecycle phase.
 */
export default function GraphPage(): React.ReactElement {
  return (
    <>
      <GraphBody />
      <ArtifactPane />
      <IngestLauncher />
    </>
  );
}
