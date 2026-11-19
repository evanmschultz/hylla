import { Button } from "@/components/ui/button";
import { useId } from "react";

type Props = {
  savedAt: number;
  /**
   * The file could not be opened, so there is no text to restore the edits
   * into: they can be saved as a new file there instead.
   */
  unopened?: boolean;
  /** Unsaved typing is on screen, which Restore would replace. */
  typedSince?: boolean;
  busy?: boolean;
  onRestore: () => void;
  onSaveAsNew: () => void;
  onDiscard: () => void;
};

/**
 * Edits kept for a file, offered until the person picks: put them back (or,
 * with no file to put them in, save them as one), or delete them. The phone
 * offers every kept copy; the desktop only one it cannot put back unasked,
 * as when the file changed on disk since. Its controls are finger size.
 */
export function DraftOffer({
  savedAt,
  unopened = false,
  typedSince = false,
  busy = false,
  onRestore,
  onSaveAsNew,
  onDiscard,
}: Props) {
  const titleId = useId();
  const why = unopened || typedSince;
  return (
    <div
      role="alert"
      aria-labelledby={titleId}
      data-tone="warning"
      className="flex shrink-0 flex-wrap items-center gap-2 border-b border-border/60 bg-amber-500/15 px-3 py-2 text-body text-foreground"
    >
      {/* Two lines of why get the width to themselves; the choices go below. */}
      <div className={why ? "min-w-0 basis-full" : "min-w-0 flex-1"}>
        <p id={titleId}>
          Unsaved edits from {new Date(savedAt).toLocaleString()}
        </p>
        {unopened ? <p>The file could not be opened.</p> : null}
        {typedSince ? (
          <>
            <p>You typed here since. Restore replaces what you typed.</p>
            <p>
              Discard dismisses this offer and leaves your current text in the
              editor.
            </p>
          </>
        ) : null}
      </div>
      {unopened ? (
        <Button
          variant="outline"
          size="touch"
          disabled={busy}
          onClick={onSaveAsNew}
        >
          Save as new file
        </Button>
      ) : (
        <Button variant="outline" size="touch" onClick={onRestore}>
          Restore
        </Button>
      )}
      <Button variant="ghost" size="touch" disabled={busy} onClick={onDiscard}>
        Discard
      </Button>
    </div>
  );
}
