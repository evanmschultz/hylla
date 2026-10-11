import { cn } from "@/lib/utils";
import type * as React from "react";

/** The bubble's look, read by the theme contrast check. */
export const COUNT_BUBBLE =
  "pointer-events-none inline-flex h-[1.125rem] min-w-[1.125rem] items-center justify-center rounded-full bg-count-accent px-1 text-small leading-none font-bold text-primary-foreground tabular-nums";

/**
 * A count on an icon: how much is new at the place the icon opens — the
 * bell's, and each terminal row's on the phone. The phone's bar draws a dot
 * instead (`new-dot.tsx`, DL-612). In the
 * theme's accent, so it follows the theme, never a fixed colour (DL-604 item
 * 2), darkened or lightened just enough where the theme's own accent leaves
 * its number under AA (`readableAccent.ts`).
 *
 * Bold, at the small size: it is what asks for attention (DL-598 item 4).
 *
 * Drawn only, never read out: the control it sits on says the count in its
 * own name, which is where a screen reader looks for it.
 */
export function CountBubble({
  count,
  className,
}: {
  count: number;
  className?: string;
}): React.ReactElement | null {
  if (count <= 0) return null;
  return (
    <span
      data-count-bubble=""
      aria-hidden="true"
      className={cn(COUNT_BUBBLE, className)}
    >
      {count > 99 ? "99+" : count}
    </span>
  );
}

/** What a control with a count says after its name, or nothing. */
export function newWords(count: number): string {
  return count > 0 ? `, ${count} new` : "";
}
