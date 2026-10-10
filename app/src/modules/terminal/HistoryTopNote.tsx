import { type RefObject, useLayoutEffect } from "react";
import { COVER_TOP_VAR } from "./TerminalCover";

/**
 * Said at the oldest row a phone holds, where older output stays on the
 * computer. Drawn in the scroll above the grid's first row, never over it:
 * every row it would cover is one the reader came to the top to read. Outside
 * the grid, so no program's redraw can write over it.
 */
export function HistoryTopNote({
  ref,
}: {
  ref?: React.Ref<HTMLParagraphElement>;
}): React.ReactElement {
  return (
    <p
      ref={ref}
      role="status"
      data-testid="history-top-note"
      className="sticky left-0 border-b border-border/60 bg-background px-3 py-2 text-body text-foreground"
    >
      Older output is on the computer.
      <br />
      This device keeps only the newest part.
    </p>
  );
}

/**
 * Keeps every cover over the view below the note while it is `shown`, so
 * neither is drawn over the other. The note scrolls with the rows, so the
 * cover's top follows the note's bottom edge up to the view's top.
 */
export function useCoverClearsNote(
  shown: boolean,
  surface: RefObject<HTMLElement | null>,
  view: RefObject<HTMLElement | null>,
  note: RefObject<HTMLElement | null>,
): void {
  useLayoutEffect(() => {
    const host = surface.current;
    const pane = view.current;
    if (!shown || !host || !pane) return;
    const place = () => {
      const bottom = (note.current?.offsetHeight ?? 0) - pane.scrollTop;
      host.style.setProperty(COVER_TOP_VAR, `${Math.max(0, bottom)}px`);
    };
    place();
    pane.addEventListener("scroll", place, { passive: true });
    // A new width or font wraps the note onto more or fewer lines.
    const sized = new ResizeObserver(place);
    if (note.current) sized.observe(note.current);
    return () => {
      pane.removeEventListener("scroll", place);
      sized.disconnect();
      host.style.removeProperty(COVER_TOP_VAR);
    };
  }, [shown, surface, view, note]);
}
