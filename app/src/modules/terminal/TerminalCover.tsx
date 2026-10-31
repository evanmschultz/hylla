import { cn } from "@/lib/utils";
import * as React from "react";

/** What a cover over a touch-driven terminal is told about its rows. */
export type CoverTouch = {
  /**
   * True while the rows under the cover are being read: a finger is dragging
   * them, or the view is back in the history. A cover then gives the rows its
   * whole area and keeps only its words, as a bar along the top (DL-526).
   */
  reading: boolean;
  /**
   * Hears the height of the bar while it is drawn, and 0 once it is gone: the
   * bar stands over the view's top rows, and the view must be able to bring
   * its oldest rows out from under it.
   */
  onBar?: (height: number) => void;
};

/**
 * Provided only where a finger drives the terminal: the phone's own terminals
 * and a mirror. Nothing provides it on the desktop, whose covers stay whole
 * and speak of clicking.
 */
export const CoverOnTouch = React.createContext<CoverTouch | null>(null);

/**
 * How far down the view a cover starts, set on an element above it. What
 * stands at the view's top and must stay readable, as the note that older
 * output is on the computer, sets it; nothing else does, so a cover is whole.
 */
export const COVER_TOP_VAR = "--terminal-cover-top";

/**
 * What every notice drawn over a terminal's grid is made of: "has control"
 * and "Not live" alike. At rest it covers the grid with a blur and a wash, so
 * the screen under it never reads as one to act on; while the rows are being
 * read it is a bar of the same words, and the rows show.
 *
 * Never focusable: the keyboard stays with the terminal beneath, where typing
 * goes, and a focus change here would leave it typing into nothing.
 *
 * At rest and as a bar it is the same elements with other classes. The cover
 * is a live region, and words put back into one are announced again: a reader
 * would hear who has control at every drag, though nothing had changed.
 */
export function TerminalCover({
  testId,
  layer,
  wash,
  onClick,
  action,
  attrs,
  children,
}: {
  testId: string;
  /** Which cover wins where two could stand over one grid. */
  layer: "z-10" | "z-20";
  /** How much of the grid shows through at rest. */
  wash: "bg-background/50" | "bg-background/60";
  onClick?: () => void;
  /** A button offered with the words, beside them in the bar. */
  action?: React.ReactNode;
  attrs?: Record<`data-${string}`, string>;
  /** One idea per line, each its own element. */
  children: React.ReactNode;
}): React.ReactElement {
  const touch = React.useContext(CoverOnTouch);
  const reading = touch?.reading ?? false;
  const onBar = touch?.onBar;
  const barRef = React.useRef<HTMLDivElement>(null);
  React.useLayoutEffect(() => {
    const bar = barRef.current;
    if (!reading || !onBar || !bar) return;
    const say = () => onBar(bar.offsetHeight);
    say();
    // Words wrap onto more lines at a new width or font.
    const sized = new ResizeObserver(say);
    sized.observe(bar);
    return () => {
      sized.disconnect();
      onBar(0);
    };
  }, [reading, onBar]);
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: never a tab stop by design; a keyboard acts by typing into the terminal beneath.
    <div
      data-testid={testId}
      data-reading={reading ? "true" : "false"}
      {...attrs}
      role="status"
      aria-live="polite"
      onMouseDown={(e) => e.preventDefault()}
      onClick={onClick}
      style={{ top: `var(${COVER_TOP_VAR}, 0px)` }}
      className={cn(
        "absolute inset-x-0 bottom-0 flex select-none flex-col",
        layer,
        onClick && "cursor-pointer",
        reading
          ? "justify-start"
          : cn(
              "items-center justify-center px-4 text-center backdrop-blur-[2px]",
              wash,
            ),
      )}
    >
      <div
        ref={barRef}
        data-testid={reading ? "terminal-cover-bar" : undefined}
        className={
          reading
            ? "flex items-center gap-3 border-b border-border/60 bg-background px-3 py-1 text-left"
            : "flex flex-col items-center gap-1.5"
        }
      >
        <div
          data-testid="terminal-cover-words"
          className={
            reading
              ? "flex min-w-0 flex-1 flex-col [&>*]:text-small"
              : "flex flex-col items-center gap-1.5"
          }
        >
          {children}
        </div>
        {action !== undefined && (
          <div className={reading ? undefined : "mt-1"}>{action}</div>
        )}
      </div>
    </div>
  );
}
