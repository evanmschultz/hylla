/**
 * Text shown only when asked for, under a bar naming it (DL-564). Every
 * "More" a card shows, an error box's included, is this one.
 */

import { Fold } from "@/components/ui/fold-bar";
import type { ReactElement, ReactNode } from "react";

export function More({
  title,
  ofId,
  testId,
  children,
}: {
  /** The bar's words, which also name the arrow: "Details" gives "Show details". */
  title: string;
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
      ofId={ofId}
      testId={testId}
      labelClassName="text-sm font-medium"
      // A path or a long reason has no spaces to break at, and would run out
      // of the box it is in.
      bodyClassName="mt-1 wrap-break-word whitespace-pre-wrap"
    >
      {children}
    </Fold>
  );
}
