/**
 * The graph pane's layout choice: the map of the whole graph ("Graph") or
 * the flow around one node ("Flow"). One group named "Layout" whose items a
 * screen reader hears as a set of choices with the chosen one marked; Tab
 * reaches the chosen one and the arrow keys move between them.
 */

import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { ReactElement } from "react";

export type GraphPaneLayout = "graph" | "flow";

/** Each layout's words, in the order the choice offers them. */
export const GRAPH_LAYOUT_LABEL: Readonly<Record<GraphPaneLayout, string>> = {
  graph: "Graph",
  flow: "Flow",
};

export const isGraphPaneLayout = (value: unknown): value is GraphPaneLayout =>
  value === "graph" || value === "flow";

const LAYOUTS = Object.keys(GRAPH_LAYOUT_LABEL) as GraphPaneLayout[];

export function GraphLayoutChoice({
  value,
  onChange,
  touch,
}: {
  readonly value: GraphPaneLayout;
  readonly onChange: (next: GraphPaneLayout) => void;
  /** Items a finger presses: 44 px at least. */
  readonly touch: boolean;
}): ReactElement {
  return (
    <ToggleGroup
      type="single"
      variant="outline"
      size={touch ? "touch" : "sm"}
      aria-label="Layout"
      data-testid="graph-layout"
      className="shrink-0"
      value={value}
      // A press on the chosen one would clear the group: the choice stays.
      onValueChange={(next) => {
        if (isGraphPaneLayout(next)) onChange(next);
      }}
    >
      {LAYOUTS.map((layout) => (
        <ToggleGroupItem
          key={layout}
          value={layout}
          className="motion-reduce:transition-none"
        >
          {GRAPH_LAYOUT_LABEL[layout]}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}
