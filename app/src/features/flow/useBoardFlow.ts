/**
 * A flow graph read and mapped for the flow view, with every state said in
 * words: nothing asked, reading, failed, no such card, nothing to show, or
 * the graph. One hook serves both reads: the graph around one card and the
 * whole board's graph.
 *
 * It reads once per read function, and again each time `version` moves: the
 * caller passes the live-update signal it follows, so the view never stays
 * on a board that changed. While a read for a newer version runs, the last
 * graph stays shown. A newer read replaces an older one, whose answer is then
 * ignored.
 */

import { useEffect, useState } from "react";
import {
  type BoardFlowInput,
  type FlowRead,
  fromBoard,
  leftOutWords,
} from "./fromBoard";

/**
 * The one client call the view needs, bound to what it reads:
 * `HyllaClient.kanbanCardGraph` for one card, `kanbanBoardGraph` for the
 * board. A card read answers null for an id that holds no card.
 */
export type ReadFlowGraph = () => Promise<FlowRead | null>;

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

/** What the view says while nothing is read, while it reads, and on a failure. */
export interface FlowReadWords {
  readonly none: string;
  readonly loading: string;
  readonly failed: string;
}

export const CARD_FLOW_WORDS: FlowReadWords = {
  none: "No card is named, so there is no flow to show.",
  loading: "Reading the card's ties…",
  failed: "Could not read the card's ties",
};

export const BOARD_FLOW_WORDS: FlowReadWords = {
  none: "The flow layout is not chosen.",
  loading: "Reading the board's cards and ties…",
  failed: "Could not read the board's cards and ties",
};

export const MISSING_WORDS = "No card has this id.";
export const EMPTY_WORDS = "There are no cards here to show.";

export function failedWords(words: FlowReadWords, error: unknown): string {
  const why = error instanceof Error ? error.message : String(error);
  return `${words.failed}: ${why}`;
}

/** Maps one answer of the read to the view's state. */
export function boardFlowState(read: FlowRead | null): BoardFlowState {
  if (read === null) return { state: "missing", words: MISSING_WORDS };
  if (read.cards.length === 0) return { state: "empty", words: EMPTY_WORDS };
  return {
    state: "ready",
    input: fromBoard(read),
    leftOut: leftOutWords(read),
  };
}

/**
 * @param read the read to make; null reads nothing. A new function is a new
 *   graph: the view says it is reading until its answer comes.
 * @param words the words of this read's states; a constant.
 * @param version the caller's live-update signal: each new value reads again.
 */
export function useBoardFlow(
  read: ReadFlowGraph | null,
  words: FlowReadWords,
  version: unknown = 0,
): BoardFlowState {
  const [shown, setShown] = useState<{
    readonly read: ReadFlowGraph;
    readonly state: BoardFlowState;
  } | null>(null);

  // biome-ignore lint/correctness/useExhaustiveDependencies: the version stands for a change of what is read.
  useEffect(() => {
    if (read === null) return;
    let current = true;
    read().then(
      (graph) => {
        if (current) setShown({ read, state: boardFlowState(graph) });
      },
      (error: unknown) => {
        if (current)
          setShown({
            read,
            state: { state: "error", words: failedWords(words, error) },
          });
      },
    );
    return () => {
      current = false;
    };
  }, [read, words, version]);

  if (read === null) return { state: "none", words: words.none };
  if (shown === null || shown.read !== read)
    return { state: "loading", words: words.loading };
  return shown.state;
}
