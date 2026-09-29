import { useBackSwipe } from "@/lib/back";
import type * as React from "react";

/**
 * The one frame every phone screen draws inside: pinned to the visual viewport
 * (`viewport.ts`) so the keyboard shortens it rather than covering it, and
 * inset by the safe areas so nothing paints under the status bar, the notch
 * or the home indicator. The bottom inset drops while the keyboard is up —
 * the keyboard already covers the home indicator.
 *
 * A swipe in from the left edge is back, as in a browser.
 */
export function MobileShell({
  children,
}: {
  children: React.ReactNode;
}): React.ReactElement {
  useBackSwipe(true);
  return (
    <div
      data-testid="mobile-shell"
      className="fixed inset-x-0 top-[var(--vv-top,0px)] flex h-[var(--vv-height,100dvh)] flex-col overflow-hidden bg-background pt-[env(safe-area-inset-top)] pr-[env(safe-area-inset-right)] pb-[env(safe-area-inset-bottom)] pl-[env(safe-area-inset-left)] text-foreground [[data-keyboard=open]_&]:pb-0"
    >
      {children}
    </div>
  );
}
