/**
 * The flow's direction, one tap away: left to right, or top to bottom. One
 * group named "Direction" whose items a screen reader hears as a set of
 * choices with the chosen one marked; Tab reaches the chosen one and the
 * arrow keys move between them. Left to right is the default on every
 * screen, whatever its width.
 */

import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import type { ReactElement } from "react";

/** The level layout's own direction values. */
export type FlowDirection = "RIGHT" | "DOWN";

export const DEFAULT_FLOW_DIRECTION: FlowDirection = "RIGHT";

/** Each direction's words, in the order the choice offers them. */
export const DIRECTION_LABEL: Readonly<Record<FlowDirection, string>> = {
  RIGHT: "Left to right",
  DOWN: "Top to bottom",
};

export const isFlowDirection = (value: unknown): value is FlowDirection =>
  value === "RIGHT" || value === "DOWN";

const DIRECTIONS = Object.keys(DIRECTION_LABEL) as FlowDirection[];

export function FlowDirectionChoice({
  value,
  onChange,
  touch = isPhoneBuild(),
}: {
  readonly value: FlowDirection;
  readonly onChange: (next: FlowDirection) => void;
  /** Items a finger presses: 44 px at least. Left out, the phone build's. */
  readonly touch?: boolean;
}): ReactElement {
  return (
    <ToggleGroup
      type="single"
      variant="outline"
      size={touch ? "touch" : "sm"}
      aria-label="Direction"
      data-testid="flow-direction"
      value={value}
      // A press on the chosen one would clear the group: the choice stays.
      onValueChange={(next) => {
        if (isFlowDirection(next)) onChange(next);
      }}
    >
      {DIRECTIONS.map((direction) => (
        <ToggleGroupItem
          key={direction}
          value={direction}
          className="motion-reduce:transition-none"
        >
          {DIRECTION_LABEL[direction]}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}
