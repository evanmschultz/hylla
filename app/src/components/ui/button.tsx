import { cn } from "@/lib/utils";
import { cva, type VariantProps } from "class-variance-authority";
import { Slot } from "radix-ui";
import * as React from "react";

// A disabled button is not faded: a fade takes its label under what can be
// read, as a dim label on a dark accent showed. It draws the muted pair every
// theme measures at AA instead, and a filled variant adds a dashed edge, a
// shape cue no theme's colours can hide.
const DISABLED_FILL =
  "disabled:border-dashed disabled:border-muted-foreground disabled:bg-muted";

const buttonVariants = cva(
  "group/button inline-flex shrink-0 items-center justify-center rounded-md border border-transparent bg-clip-padding text-label whitespace-nowrap transition-[color,background-color,border-color,box-shadow,translate] outline-none select-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/30 data-[focus-ring]:border-ring data-[focus-ring]:ring-3 data-[focus-ring]:ring-ring/30 active:not-aria-[haspopup]:translate-y-px disabled:pointer-events-none disabled:text-muted-foreground aria-invalid:border-destructive aria-invalid:ring-3 aria-invalid:ring-destructive/20 dark:aria-invalid:border-destructive/50 dark:aria-invalid:ring-destructive/40 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
  {
    variants: {
      variant: {
        // Every variant keeps its label at 4.5:1 or more, at rest and on hover,
        // on every surface of both default themes. Hover moves the fill
        // TOWARD the text's opposite, never toward the surface: fading the
        // fill lets a light label wash out on a light theme.
        default: `bg-primary text-primary-foreground hover:bg-[color-mix(in_oklab,var(--primary)_85%,var(--foreground))] ${DISABLED_FILL}`,
        // Dark's see-through fill ties with the disabled fill in the cascade,
        // so the disabled fill is named for dark too.
        outline: `border-border bg-background hover:bg-muted hover:text-foreground aria-expanded:bg-muted aria-expanded:text-foreground dark:bg-transparent dark:hover:bg-input/30 ${DISABLED_FILL} dark:disabled:bg-muted`,
        secondary: `bg-secondary text-secondary-foreground hover:bg-secondary/80 aria-expanded:bg-secondary aria-expanded:text-secondary-foreground ${DISABLED_FILL}`,
        ghost:
          "hover:bg-muted hover:text-foreground aria-expanded:bg-muted aria-expanded:text-foreground dark:hover:bg-muted/50",
        // A solid fill with its own label colour: the one destructive pair that
        // clears AA in every shipped theme; red text on the page does not.
        // Many themes clear it by a hair, so hover keeps the fill and
        // underlines the label, and focus keeps every button's own ring: a
        // halo on hover would look like focus.
        destructive: `bg-destructive text-destructive-foreground underline-offset-2 hover:underline ${DISABLED_FILL}`,
        link: "text-[color-mix(in_oklab,var(--primary)_85%,var(--foreground))] underline-offset-4 hover:underline",
      },
      size: {
        default:
          "h-9 gap-1.5 px-3 has-data-[icon=inline-end]:pr-2.5 has-data-[icon=inline-start]:pl-2.5",
        xs: "h-6 gap-1 px-2.5 has-data-[icon=inline-end]:pr-2 has-data-[icon=inline-start]:pl-2 [&_svg:not([class*='size-'])]:size-3",
        sm: "h-8 gap-1 px-3 has-data-[icon=inline-end]:pr-2 has-data-[icon=inline-start]:pl-2",
        lg: "h-10 gap-1.5 px-4 has-data-[icon=inline-end]:pr-3 has-data-[icon=inline-start]:pl-3",
        icon: "size-9",
        "icon-xs": "size-6 [&_svg:not([class*='size-'])]:size-3",
        "icon-sm": "size-8",
        "icon-lg": "size-10",
        // What a finger presses, at the one size `globals.css` declares. Its
        // side padding is what lets a row of them fit a zoomed phone.
        touch:
          "h-(--touch-target) min-w-(--touch-target) gap-1.5 px-2.5 has-data-[icon=inline-end]:pr-2 has-data-[icon=inline-start]:pl-2",
        "icon-touch": "size-(--touch-target)",
      },
    },
    defaultVariants: {
      variant: "default",
      size: "default",
    },
  },
);

function Button({
  className,
  variant = "default",
  size = "default",
  asChild = false,
  ...props
}: React.ComponentProps<"button"> &
  VariantProps<typeof buttonVariants> & {
    asChild?: boolean;
  }) {
  const Comp = asChild ? Slot.Root : "button";

  return (
    <Comp
      data-slot="button"
      data-variant={variant}
      data-size={size}
      className={cn(buttonVariants({ variant, size, className }))}
      {...props}
    />
  );
}

/**
 * Focuses a button and draws its focus ring. A focus made by script after a
 * tap or a click draws none: the browser shows a ring only for focus that a
 * keyboard moved. A dialog that opens on its safe answer has to show which
 * button that is, so the ring is asked for by name until focus leaves.
 */
function focusWithRing(button: HTMLElement): void {
  button.dataset.focusRing = "";
  button.addEventListener(
    "blur",
    () => {
      delete button.dataset.focusRing;
    },
    { once: true },
  );
  button.focus();
}

export { Button, buttonVariants, focusWithRing };
