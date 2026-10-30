/**
 * The one chip that takes something off again (DL-546 item 1): its words and
 * a visible ×, the whole chip one press. The board's filters that are on and
 * a message's recipients are each one of these, so both look and work alike.
 *
 * One touch target tall on every build, so a finger hits it on the phone, and
 * moderate corners from the one corner setting, never a pill (DL-551).
 */

import { cn } from "@/lib/utils";
import Cancel01Icon from "@hugeicons/core-free-icons/Cancel01Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import type { ComponentProps, ReactElement, ReactNode } from "react";

type RemovableChipProps = Omit<
  ComponentProps<"button">,
  "type" | "aria-label" | "children" | "onClick"
> & {
  /** What the chip says. */
  children: ReactNode;
  /**
   * Its name, which says what a press does and starts with the words a
   * sighted reader would say: "Remove orchestrator".
   */
  removeLabel: string;
  onRemove: () => void;
  /**
   * Its words wrap onto more lines instead of hiding behind an ellipsis, for
   * a chip in a panel that may be narrower than its words.
   */
  wrap?: boolean;
};

export function RemovableChip({
  children,
  removeLabel,
  onRemove,
  wrap = false,
  className,
  ...rest
}: RemovableChipProps): ReactElement {
  return (
    <button
      type="button"
      aria-label={removeLabel}
      onClick={onRemove}
      {...rest}
      className={cn(
        "flex h-(--touch-target) max-w-full items-center gap-1.5 rounded-md border border-primary/60 bg-secondary px-3 text-label text-secondary-foreground hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring disabled:pointer-events-none disabled:opacity-50",
        wrap &&
          "h-auto min-h-(--touch-target) whitespace-normal text-left [overflow-wrap:anywhere]",
        className,
      )}
    >
      <span className={wrap ? "min-w-0" : "truncate"}>{children}</span>
      <HugeiconsIcon
        icon={Cancel01Icon}
        size={14}
        strokeWidth={2}
        aria-hidden="true"
        className="shrink-0"
      />
    </button>
  );
}
