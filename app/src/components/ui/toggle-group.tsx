"use client";

import { toggleVariants } from "@/components/ui/toggle";
import { cn } from "@/lib/utils";
import { type VariantProps } from "class-variance-authority";
import { ToggleGroup as ToggleGroupPrimitive } from "radix-ui";
import * as React from "react";

const ToggleGroupContext = React.createContext<
  VariantProps<typeof toggleVariants> & {
    spacing?: number;
    orientation?: "horizontal" | "vertical";
    /** Set while a key is moving focus in a single-choice group; null otherwise. */
    keyMove?: React.RefObject<boolean> | null;
  }
>({
  size: "default",
  variant: "default",
  spacing: 0,
  orientation: "horizontal",
  keyMove: null,
});

/** The keys a roving group moves focus with. */
const MOVE_KEYS = new Set([
  "ArrowLeft",
  "ArrowRight",
  "ArrowUp",
  "ArrowDown",
  "Home",
  "End",
  "PageUp",
  "PageDown",
]);

/**
 * A single-choice group is announced as a radio group, and there the arrow
 * keys choose as they move (WAI-ARIA APG radio group). Radix moves focus only,
 * so the option a key lands on is chosen here; a click or a Tab chooses
 * nothing more than it did.
 */
function ToggleGroup({
  className,
  variant,
  size,
  spacing = 0,
  orientation = "horizontal",
  children,
  onKeyDown,
  onPointerDown,
  ...props
}: React.ComponentProps<typeof ToggleGroupPrimitive.Root> &
  VariantProps<typeof toggleVariants> & {
    spacing?: number;
    orientation?: "horizontal" | "vertical";
  }) {
  const keyMove = React.useRef(false);
  const single = props.type === "single";
  return (
    <ToggleGroupPrimitive.Root
      data-slot="toggle-group"
      data-variant={variant}
      data-size={size}
      data-spacing={spacing}
      data-orientation={orientation}
      style={{ "--gap": spacing } as React.CSSProperties}
      className={cn(
        "group/toggle-group flex w-fit flex-row items-center gap-[--spacing(var(--gap))] data-[spacing=0]:data-[variant=outline]:rounded-md data-vertical:flex-col data-vertical:items-stretch",
        className,
      )}
      onKeyDown={(e) => {
        onKeyDown?.(e);
        if (!single || !MOVE_KEYS.has(e.key)) return;
        keyMove.current = true;
        // Radix moves focus on its next task; a key that moved nothing must
        // not leave the flag for a later Tab to pick up.
        window.setTimeout(() => {
          keyMove.current = false;
        }, 0);
      }}
      onPointerDown={(e) => {
        onPointerDown?.(e);
        keyMove.current = false;
      }}
      {...props}
    >
      <ToggleGroupContext.Provider
        value={{
          variant,
          size,
          spacing,
          orientation,
          keyMove: single ? keyMove : null,
        }}
      >
        {children}
      </ToggleGroupContext.Provider>
    </ToggleGroupPrimitive.Root>
  );
}

/** Exported so the theme contrast check reads the classes an item really renders. */
export const TOGGLE_GROUP_ITEM_CLASSES =
  "shrink-0 group-data-[spacing=0]/toggle-group:rounded-none group-data-[spacing=0]/toggle-group:px-3 group-data-[spacing=0]/toggle-group:shadow-none focus:z-10 focus-visible:z-10 group-data-[spacing=0]/toggle-group:has-data-[icon=inline-end]:pr-2.5 group-data-[spacing=0]/toggle-group:has-data-[icon=inline-start]:pl-2.5 group-data-horizontal/toggle-group:data-[spacing=0]:first:rounded-l-md group-data-vertical/toggle-group:data-[spacing=0]:first:rounded-t-md group-data-horizontal/toggle-group:data-[spacing=0]:last:rounded-r-md group-data-vertical/toggle-group:data-[spacing=0]:last:rounded-b-md data-[state=on]:bg-foreground data-[state=on]:text-background data-[state=on]:hover:bg-foreground data-[state=on]:hover:text-background group-data-horizontal/toggle-group:data-[spacing=0]:data-[variant=outline]:border-l-0 group-data-vertical/toggle-group:data-[spacing=0]:data-[variant=outline]:border-t-0 group-data-horizontal/toggle-group:data-[spacing=0]:data-[variant=outline]:first:border-l group-data-vertical/toggle-group:data-[spacing=0]:data-[variant=outline]:first:border-t";

function ToggleGroupItem({
  className,
  children,
  variant = "default",
  size = "default",
  onFocus,
  ...props
}: React.ComponentProps<typeof ToggleGroupPrimitive.Item> &
  VariantProps<typeof toggleVariants>) {
  const context = React.useContext(ToggleGroupContext);

  return (
    <ToggleGroupPrimitive.Item
      data-slot="toggle-group-item"
      onFocus={(e) => {
        onFocus?.(e);
        const moved = context.keyMove;
        if (!moved?.current) return;
        moved.current = false;
        if (e.currentTarget.dataset.state !== "on") e.currentTarget.click();
      }}
      data-variant={context.variant || variant}
      data-size={context.size || size}
      data-spacing={context.spacing}
      className={cn(
        TOGGLE_GROUP_ITEM_CLASSES,
        toggleVariants({
          variant: context.variant || variant,
          size: context.size || size,
        }),
        className,
      )}
      {...props}
    >
      {children}
    </ToggleGroupPrimitive.Item>
  );
}

export { ToggleGroup, ToggleGroupItem };
