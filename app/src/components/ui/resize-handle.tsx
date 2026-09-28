import * as React from "react";

import { cn } from "@/lib/utils";

/** One arrow press; with Shift, a bigger jump. */
export const RESIZE_STEP_PX = 16;
export const RESIZE_BIG_STEP_PX = 64;

export function clampSize(px: number, min: number, max: number): number {
  return Math.round(Math.min(Math.max(px, min), Math.max(min, max)));
}

/** Which way the edge moves to make the thing bigger. */
export type Grows = "left" | "right" | "up" | "down";

const ARROW: Record<Grows, { bigger: string; smaller: string }> = {
  left: { bigger: "ArrowLeft", smaller: "ArrowRight" },
  right: { bigger: "ArrowRight", smaller: "ArrowLeft" },
  up: { bigger: "ArrowUp", smaller: "ArrowDown" },
  down: { bigger: "ArrowDown", smaller: "ArrowUp" },
};

/**
 * The size a key press asks for. The arrow names the way the edge moves, so
 * `grows` says which way is bigger: a panel on the right grows leftward, a box
 * whose handle sits on top of it grows upward.
 */
export function sizeForKey(
  key: string,
  shift: boolean,
  value: number,
  min: number,
  max: number,
  grows: Grows,
): number | null {
  const step = shift ? RESIZE_BIG_STEP_PX : RESIZE_STEP_PX;
  const { bigger, smaller } = ARROW[grows];
  if (key === bigger) return clampSize(value + step, min, max);
  if (key === smaller) return clampSize(value - step, min, max);
  if (key === "Home") return min;
  if (key === "End") return Math.max(min, max);
  return null;
}

type Props = {
  /** What is resized, for the accessible name: "Resize answer box". */
  label: string;
  /** Current size in px. */
  value: number;
  min: number;
  max: number;
  grows: Grows;
  onResize: (px: number) => void;
  className?: string;
};

/**
 * A drag edge that is also a keyboard control (WAI-ARIA window splitter): Tab
 * reaches it, arrows move it, Home and End take it to its limits. A pointer
 * drag and a key press call the same `onResize`, so both are remembered.
 */
export function ResizeHandle({
  label,
  value,
  min,
  max,
  grows,
  onResize,
  className,
}: Props) {
  const drag = React.useRef<{ start: number; from: number } | null>(null);
  // A vertical bar resizes a width; a horizontal one a height.
  const vertical = grows === "left" || grows === "right";
  const sign = grows === "left" || grows === "up" ? -1 : 1;

  const onPointerDown = (e: React.PointerEvent<HTMLDivElement>): void => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture?.(e.pointerId);
    drag.current = { start: vertical ? e.clientX : e.clientY, from: value };
  };
  const onPointerMove = (e: React.PointerEvent<HTMLDivElement>): void => {
    const d = drag.current;
    if (d === null) return;
    const moved = (vertical ? e.clientX : e.clientY) - d.start;
    onResize(clampSize(d.from + sign * moved, min, max));
  };
  const endDrag = (e: React.PointerEvent<HTMLDivElement>): void => {
    if (drag.current === null) return;
    drag.current = null;
    e.currentTarget.releasePointerCapture?.(e.pointerId);
  };
  const onKeyDown = (e: React.KeyboardEvent<HTMLDivElement>): void => {
    const next = sizeForKey(e.key, e.shiftKey, value, min, max, grows);
    if (next === null) return;
    e.preventDefault();
    onResize(next);
  };

  return (
    // biome-ignore lint/a11y/useSemanticElements: an <hr> takes no focus and no keys; a focusable separator is the ARIA window-splitter pattern.
    <div
      role="separator"
      tabIndex={0}
      aria-label={label}
      aria-orientation={vertical ? "vertical" : "horizontal"}
      aria-valuenow={value}
      aria-valuemin={min}
      aria-valuemax={Math.max(min, max)}
      aria-valuetext={`${value} pixels ${vertical ? "wide" : "tall"}`}
      title={`${label}: drag, or use the arrow keys`}
      data-slot="resize-handle"
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={endDrag}
      onPointerCancel={endDrag}
      onKeyDown={onKeyDown}
      className={cn(
        "group flex shrink-0 touch-none items-center justify-center rounded-sm outline-none select-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring",
        vertical ? "w-3 cursor-ew-resize" : "h-6 w-full cursor-ns-resize",
        className,
      )}
    >
      <span
        aria-hidden
        className={cn(
          "rounded-full bg-muted-foreground/50 group-hover:bg-foreground/70 group-focus-visible:bg-foreground/70",
          vertical ? "h-10 w-1" : "h-1 w-10",
        )}
      />
    </div>
  );
}
