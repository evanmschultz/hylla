import { cn } from "@/lib/utils";
import type { ReactElement } from "react";

/** Why the board's changes are off while the computer cannot be reached. */
export const WRITES_OFF =
  "Not connected to your computer. Changes need the connection, so they are off until it is back.";

/**
 * Why they are off once the computer removed this device: no connection is
 * coming back by itself, so the line names the one act that brings it.
 */
export const WRITES_REMOVED =
  "This computer removed this device, so changes are off. Pair again to turn them back on.";

/**
 * Why a saved board stays out of date once the computer removed this device:
 * no update is coming by itself, so it names the act that brings one.
 */
export const STALE_REMOVED =
  "This computer removed this device, so this may be out of date. Pair again to update it.";

/**
 * The line every switched-off board change names as its reason, through
 * `aria-describedby` on `id`. Said where the controls are: on the board, in a
 * card's reply box, and inside a dialog, since a modal hides what is behind it.
 */
export function WritesOffNote({
  id,
  text,
  className,
  ...rest
}: {
  id: string;
  text: string;
  className?: string;
} & Omit<
  React.HTMLAttributes<HTMLParagraphElement>,
  "id" | "children"
>): ReactElement {
  return (
    <p
      id={id}
      className={cn("text-small text-muted-foreground", className)}
      {...rest}
    >
      {text}
    </p>
  );
}
