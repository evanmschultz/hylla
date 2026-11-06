import * as React from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { createHyllaClient, type GraphWindowPosition } from "@/lib/hylla";
import { graphRequestOwner, publishGraphView } from "./graphRequestOwner";
import { useGraphStore } from "./store";

/** Navigation replaces rows; cursor history never retains prior graph payloads. */
export function WindowNavigation(): React.ReactElement | null {
  const view = useGraphStore((s) => s.view);
  const scope = useGraphStore((s) => s.scope);
  const status = useGraphStore((s) => s.status);
  const [id, setId] = React.useState("");
  const [history, setHistory] = React.useState<string[]>([]);
  const nav = view?.navigation;
  React.useEffect(() => setHistory([]), [scope]);
  if (!scope || !nav || !view) return null;
  const busy = status === "loading";
  const load = async (
    position: GraphWindowPosition,
    after: string | null = null,
    edgeClass: "drawn" | "crossing" = "drawn",
  ) => {
    if (position !== "first" && useGraphStore.getState().revisionInvalid)
      return;
    const owner = graphRequestOwner();
    if (position === "first")
      useGraphStore.setState({ revisionInvalid: false });
    useGraphStore.getState().setLoading();
    try {
      await publishGraphView(
        createHyllaClient(),
        scope,
        owner,
        Promise.resolve(true),
        position,
        after,
        edgeClass,
      );
    } catch (error) {
      if (owner.current())
        useGraphStore
          .getState()
          .setError(error instanceof Error ? error.message : String(error));
    }
  };
  const c = nav.counts;
  return (
    <section
      aria-label="Graph window"
      className="fixed left-2 top-14 z-40 max-h-[45dvh] max-w-[calc(100vw-1rem)] overflow-auto rounded border bg-background p-2 text-sm"
    >
      <p>
        Nodes: {view.nodes.length} shown / {c.included_nodes} included /{" "}
        {c.raw_nodes} raw
      </p>
      <p>
        Excluded kinds:{" "}
        {Object.entries(c.excluded_by_kind)
          .map(([kind, count]) => `${kind}: ${count}`)
          .join(", ") || "none"}
      </p>
      <p>
        Edges: {view.edges.length} shown / {c.drawn_edges} drawable. Crossing:{" "}
        {c.crossing_edges}. Filtered: {c.filtered_edges}. Unresolved:{" "}
        {c.unresolved_edges}.
      </p>
      {nav.window_size === "whole_corpus" && (
        <p>Whole corpus: memory and performance are not bounded.</p>
      )}
      <div className="flex flex-wrap gap-2">
        <Button
          type="button"
          disabled={busy}
          onClick={() => {
            setHistory([]);
            void load("first");
          }}
        >
          Restart / retry
        </Button>
        <Button
          type="button"
          disabled={busy || history.length === 0}
          onClick={() => {
            const previous = history[history.length - 1];
            setHistory(history.slice(0, -1));
            void load({ window: previous });
          }}
        >
          Previous nodes
        </Button>
        <Button
          type="button"
          disabled={busy || !nav.next}
          onClick={() => {
            setHistory([...history, nav.window]);
            void load({ next: nav.next! });
          }}
        >
          Next nodes
        </Button>
        <Button
          type="button"
          disabled={busy || !nav.edge_next}
          onClick={() =>
            void load({ window: nav.window }, nav.edge_next, nav.edge_class)
          }
        >
          Next edge page
        </Button>
        <Button
          type="button"
          disabled={busy}
          onClick={() =>
            void load(
              { window: nav.window },
              null,
              nav.edge_class === "drawn" ? "crossing" : "drawn",
            )
          }
        >
          {nav.edge_class === "drawn"
            ? "Inspect crossing edges"
            : "Show drawn edges"}
        </Button>
      </div>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          setHistory([...history, nav.window]);
          void load({ at_id: id });
        }}
      >
        <label>
          Exact node ID{" "}
          <Input
            value={id}
            onChange={(event) => setId(event.target.value)}
            className="border bg-background"
          />
        </label>
        <Button type="submit" disabled={busy || !id}>
          Go to ID
        </Button>
      </form>
      {view.inspection_edges?.map((edge, index) => (
        <p key={`${edge.from}-${edge.to}-${index}`}>
          {edge.relation_kind ?? edge.edge_family}:{" "}
          {[edge.from, edge.to].map((endpoint) => (
            <Button
              key={endpoint}
              type="button"
              disabled={busy}
              onClick={() => {
                setHistory([...history, nav.window]);
                void load({ at_id: endpoint });
              }}
              className="break-all underline"
            >
              {endpoint}
            </Button>
          ))}
        </p>
      ))}
    </section>
  );
}
