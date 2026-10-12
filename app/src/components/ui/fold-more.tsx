/**
 * Text shown only when asked for, under a bar naming it (DL-564). Every
 * "More" a card shows, an error box's included, is this one.
 */

import { Fold } from "@/components/ui/fold-bar";
import type { ReactElement, ReactNode } from "react";

export function More({
  title,
  summary,
  ofId,
  testId,
  startsOpen = false,
  children,
}: {
  /** Open at first, where what it holds is what the reader came for. */
  startsOpen?: boolean;
  /** The bar's words, which also name the arrow: "Details" gives "Show details". */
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
  return (
    <Fold
      title={title}
      label={summary}
      ofId={ofId}
      testId={testId}
      defaultFolded={!startsOpen}
      labelClassName={summary === undefined ? "text-label" : undefined}
      // A path or a long reason has no spaces to break at, and would run out
      // of the box it is in, however narrow: it breaks anywhere it must. Its
      // own line breaks and spaces are kept, and a space at a line's end
      // wraps with it rather than hanging past the edge.
      bodyClassName="mt-1 wrap-anywhere whitespace-break-spaces"
    >
      {children}
    </Fold>
  );
}
