import { InformationCircleIcon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type PointerEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { Button } from "./button";
import { Popover, PopoverContent, PopoverTrigger } from "./popover";

/** How long the mouse may be off both the button and its note before it closes. */
const LEAVE_MS = 150;

export function readingAreaPlacement(
  area: { top: number; left: number; right: number },
  viewport: { top: number; left: number; width: number },
  triggerBottom: number | null,
) {
  const right = viewport.left + viewport.width;
  const readingTop = Math.max(viewport.top + 8, area.top + 8);
  return {
    // Padding alone cannot move a note past an offscreen anchor.
    sideOffset: Math.max(4, readingTop - (triggerBottom ?? readingTop)),
    // The reading area's bottom must not limit a portalled note's room.
    collisionPadding: {
      top: Math.max(8, area.top - viewport.top + 8),
      right: Math.max(8, right - area.right + 8),
      bottom: 8,
      left: Math.max(8, area.left - viewport.left + 8),
    },
  };
}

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
  getCollisionBoundary,
}: {
  /** The button's accessible name, e.g. "About fonts". */
  label: string;
  children: ReactNode;
  /** A finger's target size, for the phone. */
  touch?: boolean;
  /** Supplies the reading area's top and sides; notes may extend to the window bottom. */
  getCollisionBoundary?: (trigger: HTMLButtonElement) => Element | null;
}) {
  const [collisionBoundary, setCollisionBoundary] = useState<Element | null>(
    null,
  );
  const triggerNode = useRef<HTMLButtonElement | null>(null);
  const [sideOffset, setSideOffset] = useState(4);
  const triggerRef = useCallback(
    (trigger: HTMLButtonElement | null) => {
      triggerNode.current = trigger;
      setCollisionBoundary(
        trigger === null ? null : (getCollisionBoundary?.(trigger) ?? null),
      );
    },
    [getCollisionBoundary],
  );
  const [open, setOpen] = useState(false);
  const [collisionPadding, setCollisionPadding] = useState<
    number | { top: number; right: number; bottom: number; left: number }
  >(8);
  useLayoutEffect(() => {
    if (!open || !collisionBoundary) return;
    const measure = () => {
      const area = collisionBoundary.getBoundingClientRect();
      const viewport = window.visualViewport;
      const placement = readingAreaPlacement(
        area,
        {
          top: viewport?.offsetTop ?? 0,
          left: viewport?.offsetLeft ?? 0,
          width: viewport?.width ?? window.innerWidth,
        },
        triggerNode.current?.getBoundingClientRect().bottom ?? null,
      );
      setSideOffset(placement.sideOffset);
      setCollisionPadding(placement.collisionPadding);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(collisionBoundary);
    window.addEventListener("resize", measure);
    window.addEventListener("scroll", measure, true);
    window.visualViewport?.addEventListener("resize", measure);
    window.visualViewport?.addEventListener("scroll", measure);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", measure);
      window.removeEventListener("scroll", measure, true);
      window.visualViewport?.removeEventListener("resize", measure);
      window.visualViewport?.removeEventListener("scroll", measure);
    };
  }, [open, collisionBoundary]);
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
          ref={triggerRef}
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
        sideOffset={collisionBoundary ? sideOffset : 4}
        style={
          collisionBoundary
            ? {
                minWidth: 0,
                maxWidth:
                  "min(var(--radix-popover-content-available-width), calc(100vw - 2rem))",
              }
            : undefined
        }
        // Kept off the window's edge, where its border was cut off.
        collisionPadding={collisionBoundary ? collisionPadding : 8}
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
