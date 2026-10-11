/**
 * Where the board is scrolled to, kept while a card takes its place and put
 * back when the reader returns (DL-460). The board stays mounted while
 * hidden, and the engine keeps the offsets of the boxes inside it: the column
 * strip and each column come back where they were, measured in Chromium and
 * WebKit (`board-card-in-place.spec.ts`). What is lost is the scroll of the
 * boxes AROUND the board, the page above all, which shrinks to the card's
 * height while it is shown; those are put back here.
 *
 * The board can change while a card is open: cards added above, or answered
 * away from the waiting list. So the card the reader left from is put back
 * where it was on screen, not only the offsets as they were. As near as the
 * scroll reaches: columns all stand as tall as the tallest, so cards added
 * above in a shorter one move the card down without making the page longer,
 * and a page already at its end cannot follow.
 *
 * @param root the board's own box
 * @param anchor the card the reader opened, where the board shows it
 * @returns puts every offset back, then the card where it was, given the
 *   card as the board shows it now; an element gone since is skipped
 */
export function keepScroll(
  root: HTMLElement,
  anchor: HTMLElement | null,
): (anchorNow: HTMLElement | null) => void {
  const at: { el: HTMLElement; top: number; left: number }[] = [];
  for (let el: HTMLElement | null = root; el; el = el.parentElement) {
    if (el.scrollTop !== 0 || el.scrollLeft !== 0)
      at.push({ el, top: el.scrollTop, left: el.scrollLeft });
  }
  const anchorTop = anchor?.getBoundingClientRect().top ?? null;
  return (anchorNow) => {
    for (const { el, top, left } of at) {
      if (!el.isConnected) continue;
      el.scrollTop = top;
      el.scrollLeft = left;
    }
    if (anchorTop === null || anchorNow === null || !anchorNow.isConnected)
      return;
    const moved = anchorNow.getBoundingClientRect().top - anchorTop;
    if (Math.abs(moved) < 1) return;
    const scroller = scrollerOf(anchorNow);
    if (scroller !== null) scroller.scrollTop += moved;
  };
}

/** Whether the board, or any box around it, is scrolled down from its top. */
export function scrolledFromTop(root: HTMLElement): boolean {
  for (let el: HTMLElement | null = root; el; el = el.parentElement) {
    if (el.scrollTop !== 0) return true;
  }
  return false;
}

/** The board's top: every box around it, and its own, scrolled to the start. */
export function scrollToTop(root: HTMLElement): void {
  for (let el: HTMLElement | null = root; el; el = el.parentElement) {
    if (el.scrollTop !== 0) el.scrollTop = 0;
  }
}

/** The nearest box around `el` that scrolls up and down, else the page. */
function scrollerOf(el: HTMLElement): HTMLElement | null {
  for (let at = el.parentElement; at; at = at.parentElement) {
    const { overflowY } = getComputedStyle(at);
    if (
      (overflowY === "auto" || overflowY === "scroll") &&
      at.scrollHeight > at.clientHeight
    )
      return at;
  }
  return document.scrollingElement as HTMLElement | null;
}
