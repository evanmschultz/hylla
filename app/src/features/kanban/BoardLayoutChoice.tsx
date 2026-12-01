/**
 * The board's layout choice: the columns ("Board") or the flow of its cards
 * ("Flow"). One group named "Layout" whose items a screen reader hears as a
 * set of choices with the chosen one marked; Tab reaches the chosen one and
 * the arrow keys move between them.
 */

import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import type { ReactElement } from "react";
import {
  type BoardLayout,
  isBoardLayout,
  LAYOUT_LABEL,
} from "./useBoardLayout";

const LAYOUTS = Object.keys(LAYOUT_LABEL) as BoardLayout[];

export function BoardLayoutChoice({
  value,
  onChange,
}: {
  readonly value: BoardLayout;
  readonly onChange: (next: BoardLayout) => void;
}): ReactElement {
  return (
    <ToggleGroup
      type="single"
      variant="outline"
      size={isPhoneBuild() ? "touch" : "sm"}
      aria-label="Layout"
      data-testid="kanban-layout"
      value={value}
      // A press on the chosen one would clear the group: the choice stays.
      onValueChange={(next) => {
        if (isBoardLayout(next)) onChange(next);
      }}
    >
      {LAYOUTS.map((layout) => (
        <ToggleGroupItem key={layout} value={layout}>
          {LAYOUT_LABEL[layout]}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}
