/**
 * Text cut to its box with an ellipsis, so a cut is always seen, and read
 * whole on request: a screen reader hears all of it, and while it is cut a
 * pointer over it or a key's focus on it shows it whole. Text that fits is
 * plain text and takes no stop in the tab order.
 */

import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import { type ReactElement, useLayoutEffect, useRef, useState } from "react";

/**
 * Whether `el`'s text runs past its box: the same overflow the browser draws
 * the ellipsis for, so the two never disagree.
 */
export function isClipped(el: HTMLElement): boolean {
  return el.clientWidth > 0 && el.scrollWidth > el.clientWidth;
}

export function ClippedText({
  text,
  full = text,
  className,
  inline = false,
}: {
  text: string;
  /** What is shown whole where `text` is cut; `text` itself by default. */
  full?: string;
  className?: string;
  /** One word in a line of them, rather than a block of its own. */
  inline?: boolean;
}): ReactElement {
  const ref = useRef<HTMLSpanElement>(null);
  const [clipped, setClipped] = useState(false);
  const [open, setOpen] = useState(false);
  const escaped = useRef(false);
  // The tooltip closes when anything around its text scrolls, and a key's
  // focus scrolls a cut word in a scrolled box into view: shown and gone at
  // once. While the text still has the focus or the pointer it stays, until
  // Escape, a blur or the pointer leaving.
  const onOpenChange = (next: boolean) => {
    const el = ref.current;
    const held =
      el !== null && (el === document.activeElement || el.matches(":hover"));
    if (!next && held && !escaped.current) return;
    escaped.current = false;
    setOpen(next);
  };
  useLayoutEffect(() => {
    // New words need a new measure.
    void text;
    const el = ref.current;
    if (el === null) return;
    const measure = () => setClipped(isClipped(el));
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(measure);
    watch.observe(el);
    return () => watch.disconnect();
  }, [text]);
  // One tree whether cut or not: a span moved under a new parent is a new
  // element, and the watch above would keep the old one. Its own provider:
  // the text is used inside views drawn without the app's.
  return (
    <TooltipProvider>
      <Tooltip open={clipped && open} onOpenChange={onOpenChange}>
        <TooltipTrigger asChild>
          <span
            ref={ref}
            className={cn(
              "min-w-0 truncate",
              inline ? "inline-block max-w-full align-bottom" : "block",
              clipped &&
                "rounded-sm focus-visible:outline-2 focus-visible:outline-ring",
              className,
            )}
            data-clipped={clipped ? "" : undefined}
            tabIndex={clipped ? 0 : undefined}
          >
            {text}
          </span>
        </TooltipTrigger>
        <TooltipContent
          className="wrap-anywhere"
          onEscapeKeyDown={() => {
            escaped.current = true;
          }}
        >
          {full}
        </TooltipContent>
      </Tooltip>
    </TooltipProvider>
  );
}
