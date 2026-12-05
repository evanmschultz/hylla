/**
 * The graph pane's kept choices: its layout, the map or the flow, the flow's
 * direction, the edges the flow follows, and whether the map draws packages.
 * Remembered on this device, as the board's are, each under a key of its own,
 * so the graph's flow and the board's flow keep their own directions.
 */

import {
  CODE_FLOW_MODE_LABEL,
  DEFAULT_CODE_FLOW_MODE,
  isCodeFlowMode,
} from "@/features/flow/CodeFlowModeChoice";
import {
  DEFAULT_FLOW_DIRECTION,
  DIRECTION_LABEL,
  type FlowDirection,
  isFlowDirection,
} from "@/features/flow/FlowDirectionChoice";
import {
  GRAPH_LAYOUT_LABEL,
  type GraphPaneLayout,
  isGraphPaneLayout,
} from "@/features/flow/GraphLayoutChoice";
import {
  type KeptChoice,
  useKeptChoice,
  useKnownKeptChoice,
} from "@/features/kanban/useKeptChoice";
import type { AppStore } from "@/lib/appStore";
import type { CodeFlowMode } from "@/lib/hylla";
import {
  GRAPH_PACKAGES_LABEL,
  type GraphPackages,
  isGraphPackages,
} from "./PackagesSwitch";

/** The key the layout is kept under. There is one graph pane. */
export const GRAPH_LAYOUT_KEY = "graph.layout";

/** The key the flow's direction is kept under. */
export const GRAPH_FLOW_DIRECTION_KEY = "graph.flow.direction";

const LAYOUT: KeptChoice<GraphPaneLayout> = {
  key: GRAPH_LAYOUT_KEY,
  fallback: "graph",
  isChoice: isGraphPaneLayout,
  label: GRAPH_LAYOUT_LABEL,
  what: "layout",
};

const DIRECTION: KeptChoice<FlowDirection> = {
  key: GRAPH_FLOW_DIRECTION_KEY,
  fallback: DEFAULT_FLOW_DIRECTION,
  isChoice: isFlowDirection,
  label: DIRECTION_LABEL,
  what: "flow direction",
};

/** The key the flow's mode is kept under. */
export const GRAPH_FLOW_MODE_KEY = "graph.flow.mode";

const MODE: KeptChoice<CodeFlowMode> = {
  key: GRAPH_FLOW_MODE_KEY,
  fallback: DEFAULT_CODE_FLOW_MODE,
  isChoice: isCodeFlowMode,
  label: CODE_FLOW_MODE_LABEL,
  what: "flow mode",
};

/**
 * The pane's layout, and whether it is known yet: the pane draws neither
 * layout for the fallback while the kept layout is read.
 *
 * @param store where the choice is kept; `null` keeps it for the page only.
 *   Defaults to the app's `settings` store wherever the app runs.
 */
export function useGraphPaneLayout(
  store?: AppStore | null,
): [GraphPaneLayout, (next: GraphPaneLayout) => void, boolean] {
  return useKnownKeptChoice(LAYOUT, store);
}

/** The key the packages switch is kept under. */
export const GRAPH_PACKAGES_KEY = "graph.packages";

const PACKAGES: KeptChoice<GraphPackages> = {
  key: GRAPH_PACKAGES_KEY,
  fallback: "hidden",
  isChoice: isGraphPackages,
  label: GRAPH_PACKAGES_LABEL,
  what: "packages switch",
};

/**
 * Whether the map draws the background kinds (packages and lock files), off
 * until turned on, and whether the choice is known yet: the map reads nothing
 * for the fallback while the kept choice is read.
 *
 * @param store as for {@link useGraphPaneLayout}.
 */
export function useGraphPackages(
  store?: AppStore | null,
): [GraphPackages, (next: GraphPackages) => void, boolean] {
  return useKnownKeptChoice(PACKAGES, store);
}

/** @param store as for {@link useGraphPaneLayout}. */
export function useGraphFlowDirection(
  store?: AppStore | null,
): [FlowDirection, (next: FlowDirection) => void] {
  return useKeptChoice(DIRECTION, store);
}

/**
 * The flow's mode, and whether it is known yet: the flow reads nothing for
 * the fallback while the kept mode is read.
 *
 * @param store as for {@link useGraphPaneLayout}.
 */
export function useGraphFlowMode(
  store?: AppStore | null,
): [CodeFlowMode, (next: CodeFlowMode) => void, boolean] {
  return useKnownKeptChoice(MODE, store);
}
