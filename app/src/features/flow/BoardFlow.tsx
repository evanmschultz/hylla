/**
 * The board's flow view on the dev bench: `graph.html?flowboard=<card id>`,
 * served by `vite dev` only and linked from no menu. It reads the card graph
 * around that card once, lays it out on the worker and draws it with the
 * flow surface: cards are boxes, a parent comes before its sub-cards, links
 * are edges, and a blocked-by is a wait edge. A click selects a box, and the
 * surface's key shows its whole title; Esc or a click on the background
 * clears it. Every state, and what the read left out, is said in words.
 */

import { createHyllaClient } from "@/lib/hylla";
import { type ReactElement, useEffect, useState } from "react";
import { FlowSurface } from "./FlowSurface";
import type { FlowLayout } from "./flowIndex";
import { type BoardFlowInput, shownWords } from "./fromBoard";
import { createLevelLayoutClient } from "./layout/levelLayoutClient";
import { type ReadCardGraph, useBoardFlow } from "./useBoardFlow";

type Laid =
  | { readonly state: "busy" }
  | { readonly state: "error"; readonly words: string }
  | {
      readonly state: "ready";
      readonly input: BoardFlowInput;
      readonly layout: FlowLayout;
    };

export default function BoardFlow(): ReactElement {
  const [cardId] = useState(() =>
    new URLSearchParams(window.location.search).get("flowboard"),
  );
  const [read] = useState<ReadCardGraph>(() => {
    const client = createHyllaClient();
    return (id: string) => client.kanbanCardGraph(id);
  });
  const flow = useBoardFlow(read, cardId);
  const [laid, setLaid] = useState<Laid>({ state: "busy" });
  const [selected, setSelected] = useState<string | null>(null);

  const input = flow.state === "ready" ? flow.input : null;
  useEffect(() => {
    if (input === null) return;
    const client = createLevelLayoutClient();
    setLaid({ state: "busy" });
    setSelected(input.focus);
    client
      .layout(input.graph, {}, { keep: true })
      .then(({ result }) => setLaid({ state: "ready", input, layout: result }))
      .catch((error: unknown) => {
        if (error instanceof DOMException && error.name === "AbortError")
          return;
        setLaid({
          state: "error",
          words: `Could not lay out the cards: ${String(error)}`,
        });
      });
    return () => client.dispose();
  }, [input]);

  const status =
    flow.state !== "ready"
      ? flow.words
      : laid.state === "error"
        ? laid.words
        : laid.state === "busy"
          ? "Laying out the cards…"
          : [...shownWords(laid.input), ...flow.leftOut].join(" ");

  return (
    <div className="flex h-dvh flex-col bg-background text-foreground">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b px-4 py-2 text-body">
        <h1 className="font-bold">Flow</h1>
        <span className="text-muted-foreground" role="status">
          {status}
        </span>
      </div>
      <div className="min-h-0 flex-1">
        {flow.state === "ready" && laid.state === "ready" && (
          <FlowSurface
            layout={laid.layout}
            boxWidth={laid.input.width}
            boxHeight={laid.input.height}
            nodes={laid.input.nodes}
            edges={laid.input.edges}
            selected={selected}
            label="Flow of the board's cards"
            onNodeClick={setSelected}
            onNodeDoubleClick={() => {}}
            onNodePin={() => {}}
            onUnpin={() => {}}
            onClearSelection={() => setSelected(null)}
            onBackgroundClick={() => setSelected(null)}
          />
        )}
      </div>
    </div>
  );
}
