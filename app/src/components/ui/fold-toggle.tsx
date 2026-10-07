/**
 * The one control that folds a part of the screen away and brings it back
 * (DL-546 item 1): an up or down arrow at the part's right edge. The arrow
 * points the way the part moves: a part at the top folds up, a part pinned at
 * the bottom folds down, and each comes back the other way.
 *
 * A press never takes focus, so text being typed keeps the keyboard.
 */

import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { useTap } from "@/modules/terminal/lib/useTap";
import { ArrowDown01Icon, ArrowUp01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import type { ComponentProps, ReactElement } from "react";

type FoldToggleProps = Omit<
  ComponentProps<typeof Button>,
  | "onClick"
  | "aria-label"
  | "aria-expanded"
  | "title"
  | "children"
  | "type"
  | "variant"
  | "size"
> & {
  folded: boolean;
  onToggle: () => void;
  /** What folds, as its name ends: "header" gives "Hide header". */
  what: string;
  /** Where the part sits, so the arrow points the way it goes. */
  foldsTo?: "top" | "bottom";
  /**
   * A word shown before the arrow, where several parts fold in one place and
   * the arrow alone cannot say which is which.
   */
  label?: string;
};

export function FoldToggle({
  folded,
  onToggle,
  what,
  foldsTo = "top",
  label,
  className,
  ...rest
}: FoldToggleProps): ReactElement {
  const name = folded ? `Show ${what}` : `Hide ${what}`;
  // On a finger's lift: iOS WebKit can hold the click back, and the lift's
  // own default, a press that moves focus, is stopped.
  const tap = useTap(onToggle);
  const up = (foldsTo === "top") !== folded;
  return (
    <Button
      type="button"
      variant="ghost"
      size={label ? "touch" : "icon-touch"}
      aria-label={name}
      // The state as a state, so it is heard as one and not only in the name.
      aria-expanded={!folded}
      title={name}
      onMouseDown={(e) => e.preventDefault()}
      {...tap}
      {...rest}
      // An open part is the usual state, and the arrow alone says it: filled
      // as a menu's open trigger is, every open comment would carry a disc.
      // A worded toggle, one of a row of which one is open, keeps the fill.
      className={cn(
        label ? undefined : "aria-expanded:bg-transparent",
        className,
      )}
    >
      {label}
      <HugeiconsIcon
        icon={up ? ArrowUp01Icon : ArrowDown01Icon}
        aria-hidden="true"
        // Beside a word, the word's size: a row of them fits a phone's width.
        className={label ? "size-4" : "size-5"}
      />
    </Button>
  );
}
