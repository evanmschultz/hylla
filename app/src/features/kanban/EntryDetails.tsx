/**
 * The circled "i" beside a card, comment, question, reply or move that shows
 * its details: who wrote it, exactly when, its id, whom it went to and how
 * far it got. A mouse hover, a tap or the keyboard opens it (`InfoTip`). Every
 * value selects as text, and the ones pasted elsewhere have a Copy button, so
 * no mouse is needed to take them.
 */

import { InfoTip } from "@/components/ui/info-tip";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { memo, type ReactElement } from "react";
import { useBoardNames } from "./boardNames";
import { CopyText } from "./CopyText";
import { type Detailed, detailRows } from "./itemDetails";

// The thread's top and sides keep the header clear without limiting note height.
function detailsBoundary(trigger: HTMLButtonElement): Element | null {
  return trigger.closest('[data-testid="kanban-card-body"]');
}

/**
 * @param what what the item is and who wrote it, "comment by planner": the
 *   button and its popover are named by it
 *
 * Drawn again only when what it is handed changes: every item has one, and
 * a part of the card drawn again for another reason must not draw them all.
 */
export const EntryDetails = memo(function EntryDetails({
  item,
  what,
}: {
  item: Detailed;
  what: string;
}): ReactElement {
  const phone = isPhoneBuild();
  const { aliases } = useBoardNames();
  return (
    <InfoTip
      label={`Details of ${what}`}
      touch={phone}
      getCollisionBoundary={detailsBoundary}
    >
      <dl
        data-entry-details={item.id}
        // Drawn outside the card, so it says for itself that it selects.
        data-readable=""
        className="flex flex-col gap-2"
      >
        {detailRows(item, aliases).map((row) => (
          <div key={row.label} className="flex min-w-0 flex-col gap-0.5">
            <dt className="text-muted-foreground wrap-anywhere">{row.label}</dt>
            <dd className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
              <span className="min-w-0 wrap-anywhere text-foreground">
                {row.value}
              </span>
              {row.copy && (
                <CopyText
                  text={row.value}
                  words="Copy"
                  name={`Copy ${row.label}`}
                  size={phone ? "touch" : "xs"}
                />
              )}
            </dd>
          </div>
        ))}
      </dl>
    </InfoTip>
  );
});
