/**
 * The one sign that files dragged over a place will land there: a panel over
 * the whole place, saying what a drop does. The terminal and the board's
 * composers draw this same one, so a drop target looks alike everywhere.
 *
 * Its parent must be positioned: it covers the parent, and takes no pointer,
 * so the drag keeps reaching what is under it.
 */

import { cn } from "@/lib/utils";
import type { ReactElement, ReactNode } from "react";

export function DropOverlay({
  children,
  className,
}: {
  /** What a drop here does, in a few words. */
  children: ReactNode;
  className?: string;
}): ReactElement {
  return (
    <div
      data-drop-overlay=""
      className={cn(
        "pointer-events-none absolute inset-2 z-20 grid place-items-center rounded-lg border border-primary/45 bg-background/70 p-4 text-center text-sm font-medium text-foreground shadow-lg backdrop-blur-sm",
        className,
      )}
    >
      {children}
    </div>
  );
}
