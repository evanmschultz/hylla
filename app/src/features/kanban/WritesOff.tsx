import { cn } from "@/lib/utils";
import type { ReactElement } from "react";

/** Why the board's changes are off while the computer cannot be reached. */
export const WRITES_OFF =
  "Not connected to your computer. Changes need the connection, so they are off until it is back.";

/**
 * The effect alone once the computer removed this device. The phone's band
 * says why, once and in full, beside Pair again; saying it again here is the
 * same sentence five times on one screen.
 */
export const WRITES_REMOVED = "Changes are off.";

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
