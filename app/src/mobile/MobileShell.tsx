import { useBackSwipe } from "@/lib/back";
import type * as React from "react";
import { KeyboardBar } from "./KeyboardKeysBar";

/**
 * The one frame every phone screen draws inside: pinned to the visual viewport
 * (`viewport.ts`) so the keyboard shortens it rather than covering it, and
 * inset by the safe areas so nothing paints under the status bar, the notch
 * or the home indicator. The bottom inset drops while the keyboard is up —
 * the keyboard already covers the home indicator — and while the keyboard
 * bar is up, which pads below itself instead (`KeyboardBar`).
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
    <>
      <div
        data-testid="mobile-shell"
        className="fixed inset-x-0 top-[var(--vv-top,0px)] flex h-[var(--vv-height,100dvh)] flex-col overflow-hidden bg-background pt-[var(--safe-top)] pr-[var(--safe-right)] pb-[var(--safe-bottom)] pl-[var(--safe-left)] text-foreground [[data-keyboard-bar]_&]:pb-0 [[data-keyboard=open]_&]:pb-0"
      >
        {children}
      </div>
      {/* The phone's one bar, for every screen the shell holds: pairing as
          well as the desktop's App carried over the link. */}
      <KeyboardBar />
    </>
  );
}
