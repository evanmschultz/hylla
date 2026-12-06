/**
 * The board's layout choice: the columns ("Board") or the flow of its cards
 * ("Flow"). Where the header has room it is one group named "Layout" whose
 * items a screen reader hears as a set of choices with the chosen one marked;
 * Tab reaches the chosen one and the arrow keys move between them. In a
 * narrower panel the header stays one line and the board's name stays whole
 * (developer: "Then header should always be just a single line no matter the
 * device."), so the group gives way to one small button named "Layout": it
 * shows the layout in use and a press changes to the other one.
 */

import { Button } from "@/components/ui/button";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { FlowConnectionIcon, KanbanIcon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { type ReactElement, useId } from "react";
import {
  type BoardLayout,
  isBoardLayout,
  LAYOUT_LABEL,
} from "./useBoardLayout";

const LAYOUTS = Object.keys(LAYOUT_LABEL) as BoardLayout[];

/** The layout a press on the small button changes to. */
const OTHER: Readonly<Record<BoardLayout, BoardLayout>> = {
  board: "flow",
  flow: "board",
};

/** What the small button draws for the layout in use: the board's own icon,
 * as the tabs and the sidebar draw it, or a flow of joined steps. */
const LAYOUT_ICON = { board: KanbanIcon, flow: FlowConnectionIcon } as const;

export function BoardLayoutChoice({
  value,
  onChange,
}: {
  readonly value: BoardLayout;
  readonly onChange: (next: BoardLayout) => void;
}): ReactElement {
  const inUse = useId();
  const phone = isPhoneBuild();
  return (
    <>
      {/* Both are drawn and the room the header leaves the board's own
          controls picks one (`@min-[28rem]`, a container query on that room,
          as a 30rem panel with no app buttons leaves it): at 28rem the title,
          New card and Columns with their words, this group and the search
          fit one line. */}
      <ToggleGroup
        type="single"
        variant="outline"
        size={phone ? "touch" : "sm"}
        aria-label="Layout"
        data-testid="kanban-layout"
        className="hidden @min-[28rem]:flex"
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
      <Button
        variant="outline"
        size={phone ? "icon-touch" : "icon-sm"}
        aria-label="Layout"
        aria-describedby={inUse}
        data-testid="kanban-layout-compact"
        data-layout={value}
        // Under 18rem of room it takes the 28 px square of the header's
        // other buttons there (`KanbanPage`); a phone keeps its finger target.
        className={`@min-[28rem]:hidden ${phone ? "" : "@max-[18rem]:size-7"}`}
        onClick={() => onChange(OTHER[value])}
      >
        <HugeiconsIcon icon={LAYOUT_ICON[value]} aria-hidden="true" />
        {/* The layout in use, heard after the name and again when a press
            changes it. */}
        <span id={inUse} aria-live="polite" className="sr-only">
          {LAYOUT_LABEL[value]}
        </span>
      </Button>
    </>
  );
}
