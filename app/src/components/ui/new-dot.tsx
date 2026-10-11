import { cn } from "@/lib/utils";
import type * as React from "react";

/**
 * The dot's look, read by the theme contrast check. The fill is the theme's
 * own accent, nudged only where it stands under 3:1 on the bar
 * (`readableAccent.ts`); the ring in the bar's colour keeps it apart from
 * the icon it sits on.
 */
export const NEW_DOT =
  "pointer-events-none block size-2.5 rounded-full bg-new-dot ring-2 ring-card";

/**
 * Something is new where the item goes (DL-612): a dot, never a count.
 *
 * Drawn only, never read out: the control it sits on says "new" in its own
 * name, which is where a screen reader looks for it.
 */
export function NewDot({
  show,
  className,
}: {
  show: boolean;
  className?: string;
}): React.ReactElement | null {
  if (!show) return null;
  return (
    <span
      data-new-dot=""
      aria-hidden="true"
      className={cn(NEW_DOT, className)}
    />
  );
}

/** What a control with a dot says after its name, or nothing. */
export function newWord(show: boolean): string {
  return show ? ", new" : "";
}
