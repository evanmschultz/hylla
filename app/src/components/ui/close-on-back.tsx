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
  return (
    <Close
      ref={ref}
      type="button"
      hidden
      tabIndex={-1}
      aria-hidden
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
