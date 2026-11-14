import { Button } from "@/components/ui/button";
import { fieldPaused, readFieldDraft, useBoxChanges } from "@/lib/fieldDraft";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { type ReactElement, useState } from "react";

/**
 * Said over an answer box while the card's comment box, out of sight, holds
 * words this device keeps: the line, and the way to show them. Nothing while
 * the device's drafts are still opening, which says nothing of what is kept.
 *
 * @param draftKey the card's comment draft (`commentDraftKey`)
 * @param onShow puts the box on the comment, as "Comment instead" does
 */
export function UnsentComment({
  draftKey,
  onShow,
}: {
  draftKey: string;
  onShow: () => void;
}): ReactElement | null {
  // The store is read each render; a change of the box draws it again.
  const [, redraw] = useState(0);
  useBoxChanges(draftKey, () => redraw((n) => n + 1));
  if (fieldPaused(draftKey) || readFieldDraft(draftKey).trim() === "") {
    return null;
  }
  return (
    <p
      data-testid="kanban-unsent-comment"
      className="flex flex-wrap items-center gap-x-2 text-small text-muted-foreground"
    >
      <span>You have an unsent comment on this card.</span>
      <Button
        type="button"
        variant="outline"
        size={isPhoneBuild() ? "touch" : "sm"}
        // As "Comment instead": focus stays where it is until the box moves.
        onMouseDown={(e) => e.preventDefault()}
        onClick={onShow}
      >
        Show my comment
      </Button>
    </p>
  );
}
