/** The board's flow pane: the generic {@link FlowPane} with the board's words. */

import type { ReactElement } from "react";
import type { FlowDirection } from "./FlowDirectionChoice";
import { FlowPane, type FlowPaneWords } from "./FlowPane";
import type { FlowState } from "./useBoardFlow";

export const LAYING_OUT_WORDS = "Laying out the cards…";

const BOARD_WORDS: FlowPaneWords = {
  card: "card",
  tie: "tie",
  layingOut: LAYING_OUT_WORDS,
  layoutFailed: "Could not lay out the cards",
};

export function BoardFlowPane(props: {
  readonly flow: FlowState;
  /** The surface's accessible name. */
  readonly label: string;
  readonly direction: FlowDirection;
  readonly onDirectionChange: (next: FlowDirection) => void;
  /** Goes in to a card: Enter on it, or a double click. */
  readonly onOpen: (cardId: string) => void;
}): ReactElement {
  return <FlowPane {...props} words={BOARD_WORDS} />;
}
