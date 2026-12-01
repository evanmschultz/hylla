/**
 * The direction of the board's flow layout, chosen by the person: left to
 * right, or top to bottom. Remembered on this device, as the board's layout
 * is; left to right until the person chooses, on every screen.
 */

import {
  DEFAULT_FLOW_DIRECTION,
  DIRECTION_LABEL,
  type FlowDirection,
  isFlowDirection,
} from "@/features/flow/FlowDirectionChoice";
import type { AppStore } from "@/lib/appStore";
import { type KeptChoice, useKeptChoice } from "./useKeptChoice";

/** The key the direction is kept under. There is one board. */
export const FLOW_DIRECTION_KEY = "kanban.flow.direction";

const DIRECTION: KeptChoice<FlowDirection> = {
  key: FLOW_DIRECTION_KEY,
  fallback: DEFAULT_FLOW_DIRECTION,
  isChoice: isFlowDirection,
  label: DIRECTION_LABEL,
  what: "flow direction",
};

/**
 * @param store where the choice is kept; `null` keeps it for the page only.
 *   Defaults to the app's `settings` store wherever the app runs.
 */
export function useBoardFlowDirection(
  store?: AppStore | null,
): [FlowDirection, (next: FlowDirection) => void] {
  return useKeptChoice(DIRECTION, store);
}
