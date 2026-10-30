import InformationCircleIcon from "@hugeicons/core-free-icons/InformationCircleIcon";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type PointerEvent,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from "react";
import { Button } from "./button";
import { Popover, PopoverContent, PopoverTrigger } from "./popover";

/** How long the mouse may be off both the button and its note before it closes. */
const LEAVE_MS = 150;

/**
 * A circled "i" whose short note shows on a mouse hover, a tap, a click or
 * the keyboard. A note the mouse opened takes no focus, so passing over it
 * moves nothing; one opened on purpose takes focus, so a screen reader reads
 * it, and Escape gives focus back to the button.
 */
export function InfoTip({
  label,
  children,
  touch = false,
}: {
  /** The button's accessible name, e.g. "About fonts". */
  label: string;
  children: ReactNode;
  /** A finger's target size, for the phone. */
  touch?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const byHover = useRef(false);
  const leaving = useRef<ReturnType<typeof setTimeout> | null>(null);

  const stay = () => {
    if (leaving.current !== null) clearTimeout(leaving.current);
    leaving.current = null;
  };
  useEffect(
    () => () => {
      if (leaving.current !== null) clearTimeout(leaving.current);
    },
    [],
  );

  const enter = (e: PointerEvent) => {
    if (e.pointerType !== "mouse") return;
    stay();
    if (!open) {
      byHover.current = true;
      setOpen(true);
    }
  };
  const leave = (e: PointerEvent) => {
    if (e.pointerType !== "mouse" || !byHover.current) return;
    stay();
    leaving.current = setTimeout(() => {
      leaving.current = null;
      setOpen(false);
    }, LEAVE_MS);
  };

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        stay();
        byHover.current = false;
        setOpen(next);
      }}
    >
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size={touch ? "icon-touch" : "icon-xs"}
          aria-label={label}
          data-slot="info-tip"
          className="text-muted-foreground hover:text-foreground"
          onPointerEnter={enter}
          onPointerLeave={leave}
          onClick={(e) => {
            // A click on a note the mouse opened keeps it, rather than
            // closing what the person just went to read.
            if (open && byHover.current) {
              e.preventDefault();
              stay();
              byHover.current = false;
            }
          }}
        >
          <HugeiconsIcon
            icon={InformationCircleIcon}
            size={14}
            strokeWidth={1.75}
            aria-hidden
          />
        </Button>
      </PopoverTrigger>
      <PopoverContent
        aria-label={label}
        side="top"
        // Kept off the window's edge, where its border was cut off.
        collisionPadding={8}
        // A note taller than the room left scrolls inside, never off the
        // window.
        className="max-h-(--radix-popover-content-available-height) w-64 max-w-[calc(100vw-2rem)] gap-0 overflow-y-auto rounded-xl p-3 text-small"
        onPointerEnter={enter}
        onPointerLeave={leave}
        onOpenAutoFocus={(e) => {
          if (byHover.current) e.preventDefault();
        }}
      >
        {children}
      </PopoverContent>
    </Popover>
  );
}
