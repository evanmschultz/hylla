/**
 * Text shown only when asked for: a line naming it, and the one fold arrow at
 * that line's end (DL-546 item 1). Folded at first, so a long text never
 * lands on the reader first (Rule Zero). Every "More" a card shows, an error
 * box's included, is this one.
 */

import { FoldToggle } from "@/components/ui/fold-toggle";
import { type ReactElement, type ReactNode, useId, useState } from "react";

export function More({
  title,
  summary,
  ofId,
  testId,
  children,
}: {
  /** The line's words, which also name the arrow: "Details" gives "Show details". */
  title: string;
  /**
   * What the line shows in place of `title`, where it says more than a
   * name: a state with its icon. `title` then only names the arrow.
   */
  summary?: ReactNode;
  /**
   * The element whose words are heard after the arrow's own where several
   * share its words, so each names what it opens.
   */
  ofId?: string;
  testId?: string;
  children: ReactNode;
}): ReactElement {
  const [folded, setFolded] = useState(true);
  const nameId = useId();
  const bodyId = useId();
  const what = title.toLowerCase();
  return (
    <div data-testid={testId} className="flex flex-col">
      <div className="flex min-w-0 items-center gap-2">
        {summary === undefined ? (
          <span className="min-w-0 flex-1 text-sm font-medium">{title}</span>
        ) : (
          <div className="min-w-0 flex-1">{summary}</div>
        )}
        {ofId !== undefined && (
          <span id={nameId} hidden>
            {folded ? "Show" : "Hide"} {what}
          </span>
        )}
        <FoldToggle
          folded={folded}
          onToggle={() => setFolded((was) => !was)}
          what={what}
          aria-controls={bodyId}
          // Its own words, then the named element's words as shown, so
          // rendered Markdown is heard, never its marks. No separator of our
          // own: WebKit joins the parts of a name with a space, and a hidden
          // ": " between them was heard as "question : …".
          aria-labelledby={ofId === undefined ? undefined : `${nameId} ${ofId}`}
          className="-mr-2 shrink-0"
        />
      </div>
      <div
        id={bodyId}
        hidden={folded}
        data-fold-body=""
        // A path or a long reason has no spaces to break at, and would run
        // out of the box it is in.
        className="mt-1 wrap-break-word whitespace-pre-wrap"
      >
        {children}
      </div>
    </div>
  );
}
