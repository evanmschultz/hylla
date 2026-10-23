import { useBack } from "@/lib/back";
import * as React from "react";

type CloseControl = React.ComponentType<
  React.ComponentProps<"button"> & { ref?: React.Ref<HTMLButtonElement> }
>;

/**
 * Makes back close the overlay it is drawn in. Rendered inside the overlay's
 * content, which exists only while the overlay is open, so it is registered
 * exactly while the overlay shows. Back presses a hidden copy of the overlay's
 * own close control, so what happens next (focus return, `onOpenChange`) is
 * what a tap on the visible close would do.
 */
export function CloseOnBack({ as: Close }: { as: CloseControl }) {
  const ref = React.useRef<HTMLButtonElement>(null);
  useBack(() => ref.current?.click());
  // Hidden from sight, Tab and screen readers because the overlay's visible
  // close already serves them; this copy exists only for the phone's back
  // gesture. It still carries a name so no audit reads it as a nameless
  // control, and so it says what it does if it is ever exposed.
  return (
    <Close
      ref={ref}
      type="button"
      hidden
      tabIndex={-1}
      aria-hidden
      aria-label="Close"
      data-slot="close-on-back"
    />
  );
}

/**
 * Takes back while its overlay shows and does nothing with it. A bottom sheet
 * is dismissed its own way, by its close or a tap outside; back from the left
 * edge is not one of them, and it must not reach the screen under the sheet
 * either, which the sheet hides.
 */
export function HoldOnBack() {
  useBack(() => {});
  return null;
}
