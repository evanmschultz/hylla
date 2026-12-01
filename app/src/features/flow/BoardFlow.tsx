/**
 * The flow around one card on the dev bench: `graph.html?flowboard=<card id>`,
 * served by `vite dev` only and linked from no menu. It reads the card graph
 * around that card, and reads it again each time the board changes, by the
 * board reader's own live-update signal, as the board page does. Going in
 * to a card (Enter, or a double click) shows the flow around that card. The
 * direction lasts the page.
 */

import { useKanbanBoard } from "@/features/kanban/useKanbanBoard";
import { createHyllaClient } from "@/lib/hylla";
import { type ReactElement, useMemo, useState } from "react";
import { BoardFlowPane } from "./BoardFlowPane";
import {
  DEFAULT_FLOW_DIRECTION,
  type FlowDirection,
} from "./FlowDirectionChoice";
import { CARD_FLOW_WORDS, useBoardFlow } from "./useBoardFlow";

export default function BoardFlow(): ReactElement {
  const [cardId, setCardId] = useState(() =>
    new URLSearchParams(window.location.search).get("flowboard"),
  );
  const [direction, setDirection] = useState<FlowDirection>(
    DEFAULT_FLOW_DIRECTION,
  );
  const [client] = useState(() => createHyllaClient());
  const { reads } = useKanbanBoard(client);
  const read = useMemo(
    () =>
      cardId === null || cardId === ""
        ? null
        : () => client.kanbanCardGraph(cardId),
    [client, cardId],
  );
  const flow = useBoardFlow(read, CARD_FLOW_WORDS, reads);

  return (
    <div className="flex h-dvh flex-col bg-background text-foreground">
      <div className="border-b px-4 py-2 text-body">
        <h1 className="font-bold">Flow</h1>
      </div>
      <BoardFlowPane
        flow={flow}
        label="Flow of the board's cards"
        direction={direction}
        onDirectionChange={setDirection}
        onOpen={setCardId}
      />
    </div>
  );
}
