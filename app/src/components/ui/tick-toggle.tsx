import { Toggle } from "@/components/ui/toggle";
import { cn } from "@/lib/utils";
import Tick02Icon from "@hugeicons/core-free-icons/Tick02Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import type { ComponentProps } from "react";

/** The tick a chosen option carries, so chosen never shows by shade alone. */
export function PressedTick() {
  return <HugeiconsIcon icon={Tick02Icon} size={14} aria-hidden="true" />;
}

/**
 * A finger-sized on/off button whose on state shows by a tick and a border
 * as well as a shade.
 */
export function TickToggle({
  pressed,
  className,
  children,
  ...props
}: Omit<ComponentProps<typeof Toggle>, "variant" | "size">) {
  return (
    <Toggle
      variant="outline"
      size="touch"
      pressed={pressed}
      className={cn("aria-pressed:border-primary", className)}
      {...props}
    >
      {pressed && <PressedTick />}
      {children}
    </Toggle>
  );
}
