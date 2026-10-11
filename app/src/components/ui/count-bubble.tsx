import { cn } from "@/lib/utils";
import type * as React from "react";

/**
 * A count on an icon: how much is new at the place the icon opens. One fixed
 * red in both themes, so white on it clears 4.5:1 everywhere; the theme's
 * destructive red turns light in dark mode, where white on it does not.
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
      className={cn(
        "pointer-events-none inline-flex h-[1.125rem] min-w-[1.125rem] items-center justify-center rounded-full bg-red-700 px-1 text-small leading-none font-bold text-white tabular-nums",
        className,
      )}
    >
      {count > 99 ? "99+" : count}
    </span>
  );
}

/** What a control with a count says after its name, or nothing. */
export function newWords(count: number): string {
  return count > 0 ? `, ${count} new` : "";
}
