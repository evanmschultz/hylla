/**
 * The code flow's mode: which edges the flow follows. "Calls" follows calls
 * only, "Depends on" every dependency verb, and "Contains" containment. One
 * group named "Edges" whose items a screen reader hears as a set of choices
 * with the chosen one marked; Tab reaches the chosen one and the arrow keys
 * move between them.
 */

import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { CodeFlowMode } from "@/lib/hylla";
import type { ReactElement } from "react";

export const DEFAULT_CODE_FLOW_MODE: CodeFlowMode = "calls";

/** Each mode's words, in the order the choice offers them. */
export const CODE_FLOW_MODE_LABEL: Readonly<Record<CodeFlowMode, string>> = {
  calls: "Calls",
  deps: "Depends on",
  contains: "Contains",
};

export const isCodeFlowMode = (value: unknown): value is CodeFlowMode =>
  value === "calls" || value === "deps" || value === "contains";

const MODES = Object.keys(CODE_FLOW_MODE_LABEL) as CodeFlowMode[];

export function CodeFlowModeChoice({
  value,
  onChange,
  touch,
}: {
  readonly value: CodeFlowMode;
  readonly onChange: (next: CodeFlowMode) => void;
  /** Items a finger presses: 44 px at least. */
  readonly touch: boolean;
}): ReactElement {
  return (
    <ToggleGroup
      type="single"
      variant="outline"
      size={touch ? "touch" : "sm"}
      aria-label="Edges"
      data-testid="code-flow-mode"
      value={value}
      // A press on the chosen one would clear the group: the choice stays.
      onValueChange={(next) => {
        if (isCodeFlowMode(next)) onChange(next);
      }}
    >
      {MODES.map((mode) => (
        <ToggleGroupItem
          key={mode}
          value={mode}
          className="motion-reduce:transition-none"
        >
          {CODE_FLOW_MODE_LABEL[mode]}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}
