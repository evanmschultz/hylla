import { cn } from "@/lib/utils";
import type * as React from "react";

/**
 * A count on an icon: a circle, round by nature (DL-551 item 1). One fixed
 * red in both themes, so white on it clears 4.5:1 everywhere; the theme's
 * destructive red turns light in dark mode, where white on it does not.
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
        "inline-flex h-[1.125rem] min-w-[1.125rem] items-center justify-center rounded-full bg-red-700 px-1 text-[0.6875rem] leading-none font-semibold text-white tabular-nums",
        className,
      )}
    >
      {count}
    </span>
  );
}
