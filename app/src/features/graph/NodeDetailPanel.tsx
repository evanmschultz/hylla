/**
 * Node detail side panel — FE1d. Fetches `client.nodeDetail(scope, id)`
 * (`crates/hylla-fe-api/src/api.rs:58`) on {@link useGraphStore} selection
 * change and renders kind/enrichment/edge lists. Edge rows re-select their
 * peer (`select(peerId)`), letting the panel double as a graph-nav surface
 * without a second round trip through `GraphCanvas`.
 *
 * Responsive shape (CSS-first, no JS breakpoint branching): `fixed inset-0`
 * full-screen overlay + backdrop below `md`, `md:static md:w-80` inside
 * GraphPage's absolute right-side wrapper at `md`+. The mobile panel exposes
 * the shared selected-node fold action because it occludes GraphCanvas; the
 * duplicate canvas action is display-none below `md`.
 *
 * Lifecycle mirrors {@link useGraphData}: an `AbortController` per selection
 * gates post-await store writes (StrictMode double-mount safe — an aborted
 * fetch from a throwaway mount can never land). `scope === null` (pre-
 * bootstrap) or `selection === null` (nothing picked) both render nothing.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Spinner } from "@/components/ui/spinner";
import {
  createHyllaClient,
  type Edge,
  type HyllaClient,
  type NodeDetail,
  type NodeId,
} from "@/lib/hylla";
import * as React from "react";
import { useGraphStore } from "./store";
import { type SelectedFoldControl, selectedFoldLabel } from "./useFold";

/** Best-effort human message from an unknown throw (no console-only errors). */
function describeError(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

interface EdgeRowProps {
  edge: Edge;
  /** The panel's current node — used to pick the OTHER endpoint to display. */
  self: NodeId;
  onSelect: (id: NodeId) => void;
}

/** One incoming/outgoing edge: shows the peer id + relation, click re-selects it. */
function EdgeRow({ edge, self, onSelect }: EdgeRowProps): React.ReactElement {
  const peer = edge.from === self ? edge.to : edge.from;
  const label = edge.relation_kind ?? edge.edge_family;
  return (
    <li>
      <button
        type="button"
        className="w-full truncate rounded-sm px-2 py-1 text-left text-body hover:bg-accent focus-visible:outline focus-visible:outline-2 focus-visible:outline-ring"
        onClick={() => onSelect(peer)}
        title={peer}
      >
        <span className="text-muted-foreground">{label}</span> {peer}
      </button>
    </li>
  );
}

export interface NodeDetailPanelProps {
  /** Injected client (tests pin an HTTP transport); defaults to auto-detect. */
  client?: HyllaClient;
  /** GraphPage-owned action shared with GraphCanvas's mutually exclusive control. */
  selectedFold: SelectedFoldControl;
}

/**
 * Selection-driven inspector. Owns its own fetch lifecycle (not routed
 * through {@link useGraphStore} — this data is per-node, not graph-window-
 * wide, so it does not belong in the shared store per the store's own
 * single-writer doc).
 */
export function NodeDetailPanel({
  client,
  selectedFold,
}: NodeDetailPanelProps): React.ReactElement | null {
  const selection = useGraphStore((s) => s.selection);
  const scope = useGraphStore((s) => s.scope);
  const select = useGraphStore((s) => s.select);

  const [detail, setDetail] = React.useState<NodeDetail | null>(null);
  const [status, setStatus] = React.useState<"loading" | "ready" | "error">(
    "loading",
  );
  const [error, setError] = React.useState<string | null>(null);

  React.useEffect(() => {
    if (selection === null) return;
    // scope===null (pre-bootstrap) w/ a selection is structurally unreachable
    // today (selection only set post-bootstrap by GraphCanvas.clickNode) —
    // still fail-loud instead of leaving `status` stuck at "loading" if that
    // ever changes.
    if (scope === null) {
      setStatus("error");
      setError("No graph scope — cannot fetch node detail.");
      return;
    }
    const api = client ?? createHyllaClient();
    const ac = new AbortController();
    setStatus("loading");
    setError(null);
    api
      .nodeDetail(scope, selection)
      .then((d) => {
        if (ac.signal.aborted) return;
        setDetail(d);
        setStatus("ready");
      })
      .catch((err: unknown) => {
        if (ac.signal.aborted) return;
        setError(describeError(err));
        setStatus("error");
      });
    return () => ac.abort();
  }, [selection, scope, client]);

  // Esc closes — only while a selection (i.e. the panel) is actually open.
  React.useEffect(() => {
    if (selection === null) return;
    function onKeyDown(e: KeyboardEvent): void {
      if (e.key === "Escape") select(null);
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [selection, select]);

  if (selection === null) return null;

  return (
    <>
      {/* Backdrop: overlay-only (mobile). Docked (`md`+) has none — canvas
          stays visible + clickable beside the panel. */}
      <div
        className="fixed inset-0 z-40 bg-black/30 md:hidden"
        aria-hidden="true"
        onClick={() => select(null)}
      />
      <section
        aria-label="Node detail"
        data-testid="node-detail-panel"
        className="fixed inset-y-0 right-0 z-50 flex w-full flex-col gap-3 overflow-y-auto border-l bg-popover p-4 text-body shadow-xl md:static md:z-auto md:w-80 md:shrink-0 md:shadow-none"
      >
        <div className="flex items-center justify-between">
          <h2 data-panel-title="" className="text-panel">
            Node detail
          </h2>
          <button
            type="button"
            onClick={() => select(null)}
            aria-label="Close node detail"
            className="rounded-sm px-2 py-1 text-label hover:bg-accent focus-visible:outline focus-visible:outline-2 focus-visible:outline-ring"
          >
            Close
          </button>
        </div>
        <button
          type="button"
          onClick={selectedFold.toggle}
          disabled={!selectedFold.canFold}
          aria-pressed={selectedFold.isFolded}
          aria-label={selectedFoldLabel(selectedFold.isFolded)}
          className="self-start rounded-sm px-2 py-1 text-label hover:bg-accent focus-visible:outline focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-60 md:hidden"
          data-testid="node-detail-fold-selected"
        >
          {selectedFoldLabel(selectedFold.isFolded)}
        </button>

        {status === "loading" && (
          <div
            role="status"
            aria-label="Loading node detail"
            className="flex justify-center p-4"
          >
            <Spinner className="size-5" />
          </div>
        )}

        {status === "error" && (
          <Alert variant="destructive" data-tone="error" className="mt-1">
            <AlertTitle>Node unavailable</AlertTitle>
            <AlertDescription>
              {error ?? "Failed to load node detail."}
            </AlertDescription>
          </Alert>
        )}

        {status === "ready" && detail && (
          <>
            <div>
              <p className="text-small text-muted-foreground">id</p>
              <p
                className="break-all font-mono text-body"
                data-testid="node-detail-id"
              >
                {detail.node.core.id}
              </p>
            </div>
            <div>
              <p className="text-small text-muted-foreground">kind</p>
              <p data-testid="node-detail-kind">{detail.node.core.kind}</p>
            </div>
            <div>
              <p className="text-small text-muted-foreground">name</p>
              <p>{detail.node.core.name}</p>
            </div>
            <div>
              <p className="text-small text-muted-foreground">summary</p>
              <p data-testid="node-detail-summary-state">
                {detail.node.enrichment?.summary
                  ? detail.node.enrichment.summary
                  : detail.node.core.structural_only
                    ? "Structure only: no summary, no embedding"
                    : "not yet enriched"}
              </p>
            </div>
            <div>
              <h3 className="mb-1 text-section text-muted-foreground">
                Incoming ({detail.incoming.length})
              </h3>
              <ul data-testid="node-detail-incoming">
                {detail.incoming.map((e) => (
                  <EdgeRow
                    key={`in:${e.from}->${e.to}:${e.edge_family}:${e.relation_kind ?? ""}`}
                    edge={e}
                    self={detail.node.core.id}
                    onSelect={select}
                  />
                ))}
              </ul>
            </div>
            <div>
              <h3 className="mb-1 text-section text-muted-foreground">
                Outgoing ({detail.outgoing.length})
              </h3>
              <ul data-testid="node-detail-outgoing">
                {detail.outgoing.map((e) => (
                  <EdgeRow
                    key={`out:${e.from}->${e.to}:${e.edge_family}:${e.relation_kind ?? ""}`}
                    edge={e}
                    self={detail.node.core.id}
                    onSelect={select}
                  />
                ))}
              </ul>
            </div>
          </>
        )}
      </section>
    </>
  );
}
