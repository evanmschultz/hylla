import { cn } from "@/lib/utils";
import ArrowLeft01Icon from "@hugeicons/core-free-icons/ArrowLeft01Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import type * as React from "react";

/**
 * Back, as a plain arrow (DL-556 item 4): it returns to where the reader came
 * from, so it names no place. 44 by 44, the smallest target a finger hits
 * reliably, on every size.
 */
export function BackArrow({
  onBack,
  className,
  ...rest
}: {
  onBack: () => void;
  className?: string;
} & Omit<React.ComponentProps<"button">, "onClick" | "type">) {
  return (
    <button
      type="button"
      aria-label="Back"
      title="Back"
      onClick={onBack}
      className={cn(
        "-ml-2 flex size-11 shrink-0 items-center justify-center rounded-md text-foreground outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring",
        className,
      )}
      {...rest}
    >
      <HugeiconsIcon
        icon={ArrowLeft01Icon}
        size="1.375rem"
        strokeWidth={2}
        aria-hidden="true"
      />
    </button>
  );
}
