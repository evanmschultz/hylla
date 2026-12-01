/**
 * The card graph around one card, read once for that card and mapped for the
 * flow view, with every state said in words: nothing asked, reading, failed,
 * no such card, nothing to show, or the graph. A newer card's read replaces
 * an older one, whose answer is then ignored.
 */

import type { KanbanCardGraph } from "@/lib/hylla";
import { useEffect, useState } from "react";
import { type BoardFlowInput, fromBoard, leftOutWords } from "./fromBoard";

/** The one client call the view needs: `HyllaClient.kanbanCardGraph`. */
export type ReadCardGraph = (cardId: string) => Promise<KanbanCardGraph | null>;

export type BoardFlowState =
  | { readonly state: "none"; readonly words: string }
  | { readonly state: "loading"; readonly words: string }
  | { readonly state: "error"; readonly words: string }
  | { readonly state: "missing"; readonly words: string }
  | { readonly state: "empty"; readonly words: string }
  | {
      readonly state: "ready";
      readonly input: BoardFlowInput;
      /** What the read left out, one sentence a part. */
      readonly leftOut: readonly string[];
    };

export const NO_CARD_WORDS = "No card is named, so there is no flow to show.";
export const LOADING_WORDS = "Reading the card's ties…";
export const MISSING_WORDS = "No card has this id.";
export const EMPTY_WORDS = "There are no cards here to show.";

export function failedWords(error: unknown): string {
  const why = error instanceof Error ? error.message : String(error);
  return `Could not read the card's ties: ${why}`;
}

/** Maps one answer of the read to the view's state. */
export function boardFlowState(read: KanbanCardGraph | null): BoardFlowState {
  if (read === null) return { state: "missing", words: MISSING_WORDS };
  if (read.cards.length === 0) return { state: "empty", words: EMPTY_WORDS };
  return {
    state: "ready",
    input: fromBoard(read),
    leftOut: leftOutWords(read),
  };
}

export function useBoardFlow(
  read: ReadCardGraph,
  cardId: string | null,
): BoardFlowState {
  const [shown, setShown] = useState<{
    readonly id: string | null;
    readonly state: BoardFlowState;
  }>({ id: null, state: { state: "none", words: NO_CARD_WORDS } });

  useEffect(() => {
    if (cardId === null || cardId === "") return;
    let current = true;
    read(cardId).then(
      (graph) => {
        if (current) setShown({ id: cardId, state: boardFlowState(graph) });
      },
      (error: unknown) => {
        if (current)
          setShown({
            id: cardId,
            state: { state: "error", words: failedWords(error) },
          });
      },
    );
    return () => {
      current = false;
    };
  }, [read, cardId]);

  if (cardId === null || cardId === "")
    return { state: "none", words: NO_CARD_WORDS };
  if (shown.id !== cardId) return { state: "loading", words: LOADING_WORDS };
  return shown.state;
}
