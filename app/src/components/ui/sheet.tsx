import * as React from "react";
import { Dialog as SheetPrimitive } from "radix-ui";

import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { CloseOnBack, HoldOnBack } from "@/components/ui/close-on-back";
import { HugeiconsIcon } from "@hugeicons/react";
import Cancel01Icon from "@hugeicons/core-free-icons/Cancel01Icon";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";

function Sheet({ ...props }: React.ComponentProps<typeof SheetPrimitive.Root>) {
  return <SheetPrimitive.Root data-slot="sheet" {...props} />;
}

function SheetTrigger({
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Trigger>) {
  return <SheetPrimitive.Trigger data-slot="sheet-trigger" {...props} />;
}

function SheetClose({
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Close>) {
  return <SheetPrimitive.Close data-slot="sheet-close" {...props} />;
}

function SheetPortal({
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Portal>) {
  return <SheetPrimitive.Portal data-slot="sheet-portal" {...props} />;
}

function SheetOverlay({
  className,
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Overlay>) {
  return (
    <SheetPrimitive.Overlay
      data-slot="sheet-overlay"
      className={cn(
        "fixed inset-0 z-50 bg-black/30 duration-100 supports-backdrop-filter:backdrop-blur-sm data-open:animate-in data-open:fade-in-0 data-closed:animate-out data-closed:fade-out-0",
        className,
      )}
      {...props}
    />
  );
}

type PointerDownOutside = Parameters<
  NonNullable<
    React.ComponentProps<typeof SheetPrimitive.Content>["onPointerDownOutside"]
  >
>[0];

/**
 * Whether a press "outside" landed on the sheet itself. A menu opened from a
 * sheet turns the page's pointer events off while it is open, so a finger's
 * tap on the sheet to put the menu away reaches the sheet as a press on the
 * page. Radix weighs a touch only at its click, after the menu has gone, so
 * it reads that tap as one outside, and the sheet would close with the menu.
 */
function pressedOn(sheet: HTMLElement | null, event: PointerDownOutside) {
  if (!sheet) return false;
  const { clientX: x, clientY: y } = event.detail.originalEvent;
  const box = sheet.getBoundingClientRect();
  return x >= box.left && x <= box.right && y >= box.top && y <= box.bottom;
}

/**
 * Swallows a press or a click that lands in a sheet already closing. Radix
 * keeps the sheet drawn through its exit animation, and marks it closed; a
 * control on it is going away, so nothing on it may act. Stopped on the way
 * down, so no control inside hears it, whatever event it acts on. Not CSS
 * `pointer-events`: a control may turn its own back on (`FoldBar` does), and
 * a click from a keyboard or a screen reader ignores it.
 */
function refuseWhileClosing(event: React.SyntheticEvent<HTMLElement>) {
  if (event.currentTarget.dataset.state !== "closed") return;
  event.stopPropagation();
  event.preventDefault();
}

function SheetContent({
  className,
  children,
  side = "right",
  showCloseButton = true,
  overlayClassName,
  ref,
  onPointerDownOutside,
  onPointerDownCapture,
  onPointerUpCapture,
  onClickCapture,
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Content> & {
  side?: "top" | "right" | "bottom" | "left";
  showCloseButton?: boolean;
  /** For a sheet whose page behind must stay readable while it is open. */
  overlayClassName?: string;
}) {
  const phone = isPhoneBuild();
  const sheet = React.useRef<HTMLDivElement | null>(null);
  const setSheet = React.useCallback(
    (node: HTMLDivElement | null) => {
      sheet.current = node;
      if (typeof ref === "function") ref(node);
      else if (ref) ref.current = node;
    },
    [ref],
  );
  return (
    <SheetPortal>
      <SheetOverlay className={overlayClassName} />
      <SheetPrimitive.Content
        data-slot="sheet-content"
        data-side={side}
        className={cn(
          // Every side but the bottom reaches the top of the screen; its
          // content starts below the status bar, as its close does.
          "data-[side=left]:pt-[var(--safe-top)] data-[side=right]:pt-[var(--safe-top)] data-[side=top]:pt-[var(--safe-top)]",
          // A bottom sheet rises from the screen's edge: its top corners are
          // rounded, and its content clears the home bar and, sideways, the
          // notch. Said once here, so no caller restates it.
          "data-[side=bottom]:rounded-t-xl data-[side=bottom]:pr-[var(--safe-right)] data-[side=bottom]:pb-[var(--safe-bottom)] data-[side=bottom]:pl-[var(--safe-left)]",
          "fixed z-50 flex flex-col bg-popover bg-clip-padding text-body text-popover-foreground shadow-xl transition duration-200 ease-in-out data-[side=bottom]:inset-x-0 data-[side=bottom]:bottom-0 data-[side=bottom]:h-auto data-[side=bottom]:border-t data-[side=left]:inset-y-0 data-[side=left]:left-0 data-[side=left]:h-full data-[side=left]:w-3/4 data-[side=left]:border-r data-[side=right]:inset-y-0 data-[side=right]:right-0 data-[side=right]:h-full data-[side=right]:w-3/4 data-[side=right]:border-l data-[side=top]:inset-x-0 data-[side=top]:top-0 data-[side=top]:h-auto data-[side=top]:border-b data-[side=left]:sm:max-w-sm data-[side=right]:sm:max-w-sm data-open:animate-in data-open:fade-in-0 data-[side=bottom]:data-open:slide-in-from-bottom-10 data-[side=left]:data-open:slide-in-from-left-10 data-[side=right]:data-open:slide-in-from-right-10 data-[side=top]:data-open:slide-in-from-top-10 data-closed:animate-out data-closed:fade-out-0 data-[side=bottom]:data-closed:slide-out-to-bottom-10 data-[side=left]:data-closed:slide-out-to-left-10 data-[side=right]:data-closed:slide-out-to-right-10 data-[side=top]:data-closed:slide-out-to-top-10",
          className,
        )}
        {...props}
        ref={setSheet}
        // A keyboard's Enter or Space, and a screen reader's activation, come
        // as a click; a finger's tap may come as the press and lift alone.
        onPointerDownCapture={(e) => {
          refuseWhileClosing(e);
          if (!e.isPropagationStopped()) onPointerDownCapture?.(e);
        }}
        onPointerUpCapture={(e) => {
          refuseWhileClosing(e);
          if (!e.isPropagationStopped()) onPointerUpCapture?.(e);
        }}
        onClickCapture={(e) => {
          refuseWhileClosing(e);
          if (!e.isPropagationStopped()) onClickCapture?.(e);
        }}
        onPointerDownOutside={(event) => {
          onPointerDownOutside?.(event);
          if (pressedOn(sheet.current, event)) event.preventDefault();
        }}
      >
        {children}
        {side === "bottom" ? (
          <HoldOnBack />
        ) : (
          <CloseOnBack as={SheetPrimitive.Close} />
        )}
        {showCloseButton && (
          <SheetPrimitive.Close data-slot="sheet-close" asChild>
            <Button
              variant="ghost"
              // Its own mark: the button's slot name replaces the close's.
              data-sheet-close=""
              className={cn(
                "absolute right-4 bg-secondary",
                // A sheet that reaches the top of the screen puts its close
                // under the status bar and the notch unless it clears them.
                side === "bottom"
                  ? "top-4"
                  : "top-[calc(var(--safe-top)+1rem)]",
              )}
              size={phone ? "icon-touch" : "icon-sm"}
            >
              <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
              <span className="sr-only">Close</span>
            </Button>
          </SheetPrimitive.Close>
        )}
      </SheetPrimitive.Content>
    </SheetPortal>
  );
}

function SheetHeader({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="sheet-header"
      className={cn("flex flex-col gap-1.5 p-6", className)}
      {...props}
    />
  );
}

function SheetFooter({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="sheet-footer"
      className={cn("mt-auto flex flex-col gap-2 p-6", className)}
      {...props}
    />
  );
}

function SheetTitle({
  className,
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Title>) {
  return (
    <SheetPrimitive.Title
      data-slot="sheet-title"
      className={cn("font-heading text-panel text-foreground", className)}
      {...props}
    />
  );
}

function SheetDescription({
  className,
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Description>) {
  return (
    <SheetPrimitive.Description
      data-slot="sheet-description"
      className={cn("text-body text-muted-foreground", className)}
      {...props}
    />
  );
}

export {
  Sheet,
  SheetTrigger,
  SheetClose,
  SheetContent,
  SheetHeader,
  SheetFooter,
  SheetTitle,
  SheetDescription,
};
