import { Button } from "@/components/ui/button";
import type { ReactElement } from "react";
import type { BoardDraft } from "./boardDraft";

/**
 * Says where the board's copy stands when it needs the person, each notice
 * as a card's box says it: another device wrote on since, with its text
 * beside this one's; the board keeps none of the words, as the card is
 * deleted or archived; or the board could not be reached yet.
 */
export function DraftConflict({ draft }: { draft: BoardDraft }): ReactElement {
  return (
    <>
      <DraftClashNotice draft={draft} />
      <DraftNotKeptNotice draft={draft} />
      <DraftUnreachedNotice draft={draft} />
    </>
  );
}

/** A clash choice: as wide as the notice at most, its words wrapping. */
const CLASH_CHOICE =
  "h-auto min-h-(--touch-target) max-w-full whitespace-normal py-1 text-left [overflow-wrap:anywhere]";

/**
 * Another device wrote on the draft since this one read it: its text beside
 * this one's, and the two ways on. `null` while they agree.
 */
export function DraftClashNotice({
  draft,
}: {
  draft: BoardDraft;
}): ReactElement | null {
  const { clash } = draft;
  if (clash !== null) {
    return (
      // Shown whole over the box (`data-composer-whole`): the person chooses
      // between two texts, so each is read whole, never through a small
      // scrolling box; the thread above gives way instead.
      <div
        role="alert"
        data-testid="draft-clash"
        data-composer-whole=""
        className="flex flex-col gap-2 rounded-md border border-border p-3 text-body"
      >
        <p>
          {clash.current === null
            ? "This draft was sent or removed on the other device. Your text is kept here."
            : "This draft changed on the other device. Your text is kept here."}
        </p>
        {clash.current !== null && (
          <>
            <p className="text-small text-muted-foreground">
              The other device's text:
            </p>
            <blockquote className="whitespace-pre-wrap break-words border-l-2 border-border pl-3">
              {clash.current.text}
            </blockquote>
          </>
        )}
        {/* Kept focusable while a choice waits for its words to be kept;
            neither acts again meanwhile. */}
        <div className="flex flex-wrap gap-2">
          <Button
            type="button"
            variant="outline"
            className={CLASH_CHOICE}
            aria-disabled={draft.choosing || undefined}
            onClick={draft.keepMine}
          >
            Keep my text
          </Button>
          <Button
            type="button"
            variant="outline"
            className={CLASH_CHOICE}
            aria-disabled={draft.choosing || undefined}
            onClick={draft.takeTheirs}
          >
            {clash.current === null
              ? "Clear it here too"
              : "Use the other device's text"}
          </Button>
        </div>
      </div>
    );
  }
  return null;
}

/**
 * The board keeps none of the box's words: the card is deleted or archived,
 * or the board refused the last save.
 */
export function notKept(draft: BoardDraft): boolean {
  return draft.gone || draft.archived !== null || draft.refused !== null;
}

/**
 * The board keeps none of the words: the card was deleted, or is archived,
 * or the board refused them, said in the board's own sentence.
 * Said over the box, as a refusal is (`Composer`'s `refused`), and read
 * whole: the words it speaks of then stay in sight beside it, the thread
 * giving way where the card is short. Under Send, a short card would scroll
 * the box under the held "To" row to show it. `null` otherwise.
 */
export function DraftNotKeptNotice({
  draft,
}: {
  draft: BoardDraft;
}): ReactElement | null {
  if (draft.gone) {
    return (
      <p
        role="status"
        data-testid="draft-card-gone"
        data-composer-whole=""
        className="text-small text-muted-foreground"
      >
        This card was deleted, so this draft is no longer kept on the board.
        Your words are still here: copy them before you leave.
      </p>
    );
  }
  if (draft.archived !== null) {
    return (
      <p
        role="status"
        data-testid="draft-card-archived"
        data-composer-whole=""
        className="text-small text-muted-foreground"
      >
        {draft.archived}
      </p>
    );
  }
  if (draft.refused !== null) {
    return (
      <p
        role="status"
        data-testid="draft-refused"
        data-composer-whole=""
        className="text-small text-muted-foreground"
      >
        {draft.refused.message}
      </p>
    );
  }
  return null;
}

/**
 * The board could not be reached for the last save, while the card still
 * keeps drafts: the text is kept here and saved once it can be. `null`
 * otherwise.
 */
export function DraftUnreachedNotice({
  draft,
}: {
  draft: BoardDraft;
}): ReactElement | null {
  const { unsaved } = draft;
  if (notKept(draft)) return null;
  if (unsaved !== null) {
    return (
      <p
        role="status"
        data-testid="draft-unsaved"
        className="text-small text-muted-foreground"
      >
        Saved on this device. It reaches your other devices once the board can
        be reached ({unsaved}).
      </p>
    );
  }
  return null;
}
