/**
 * Find in the words a view has already laid out: rendered Markdown, a PDF
 * page's text layer.
 *
 * A hit is matched inside one run of text, never across two: a PDF's words
 * come as separate runs, and a hit split over runs could not be marked as
 * one. Case is ignored, as in any viewer's Find.
 *
 * Hits are marked with the CSS Custom Highlight API, which leaves the page's
 * own markup untouched; where it is missing, the hits are still counted and
 * the current one is scrolled to.
 */

/** The names the stylesheet marks hits by (`globals.css`). */
export const FIND_HIGHLIGHT = "hylla-find";
export const FIND_HIGHLIGHT_CURRENT = "hylla-find-current";

/** Every hit of `query` in `root`, in reading order. */
export function rangesIn(root: Node, query: string): Range[] {
  const needle = query.toLocaleLowerCase();
  if (needle === "") return [];
  const found: Range[] = [];
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let n = walker.nextNode(); n !== null; n = walker.nextNode()) {
    const text = (n.nodeValue ?? "").toLocaleLowerCase();
    // A lower-cased string can change length (a few letters fold to two);
    // such a run is matched on its own text, so offsets stay true.
    const hay =
      text.length === (n.nodeValue ?? "").length ? text : (n.nodeValue ?? "");
    for (
      let at = hay.indexOf(needle);
      at !== -1;
      at = hay.indexOf(needle, at + needle.length)
    ) {
      const range = document.createRange();
      range.setStart(n, at);
      range.setEnd(n, at + needle.length);
      found.push(range);
    }
  }
  return found;
}

interface HighlightRegistry {
  set(name: string, value: unknown): void;
  delete(name: string): void;
}

function registry(): HighlightRegistry | null {
  const css = (globalThis as { CSS?: { highlights?: HighlightRegistry } }).CSS;
  const Ctor = (globalThis as { Highlight?: new (...r: Range[]) => unknown })
    .Highlight;
  return css?.highlights !== undefined && Ctor !== undefined
    ? css.highlights
    : null;
}

/** Marks `all` hits, and `current` more strongly; replaces any marks. */
export function paintHits(all: Range[], current: Range | null): void {
  const reg = registry();
  if (reg === null) return;
  const Ctor = (globalThis as { Highlight: new (...r: Range[]) => unknown })
    .Highlight;
  reg.set(FIND_HIGHLIGHT, new Ctor(...all));
  reg.set(FIND_HIGHLIGHT_CURRENT, new Ctor(...(current ? [current] : [])));
}

/** Takes every hit's mark off. */
export function clearHits(): void {
  const reg = registry();
  if (reg === null) return;
  reg.delete(FIND_HIGHLIGHT);
  reg.delete(FIND_HIGHLIGHT_CURRENT);
}

/**
 * How tall the Find bar floating over the bottom of a card's file is, in px;
 * 0 while Find is closed. Set on the full-screen file, so every view inside
 * reads it: each leaves this much room under its last line and keeps the
 * current hit above it.
 */
export const FIND_ROOM_VAR = "--find-room";

/** `FIND_ROOM_VAR` as `el` inherits it; 0 outside a card's file. */
export function findRoomOf(el: Element): number {
  const room = Number.parseFloat(
    getComputedStyle(el).getPropertyValue(FIND_ROOM_VAR),
  );
  return Number.isFinite(room) && room > 0 ? room : 0;
}

/** The nearest box above `el` that scrolls up and down. */
function scrollerOf(el: Element): HTMLElement | null {
  for (let at = el.parentElement; at !== null; at = at.parentElement) {
    const y = getComputedStyle(at).overflowY;
    if ((y === "auto" || y === "scroll") && at.scrollHeight > at.clientHeight) {
      return at;
    }
  }
  return null;
}

/**
 * Brings `range` to the middle of the view that scrolls it, and above the
 * Find bar over the bottom of a card's file: centred, a hit near the end of
 * the file can still land under the bar, which covers the bottom of it.
 */
export function revealRange(range: Range): void {
  const holder =
    range.startContainer instanceof Element
      ? range.startContainer
      : range.startContainer.parentElement;
  if (holder === null) return;
  holder.scrollIntoView?.({ block: "center", inline: "nearest" });
  const room = findRoomOf(holder);
  const scroller = room > 0 ? scrollerOf(holder) : null;
  if (scroller === null) return;
  const clear = scroller.getBoundingClientRect().bottom - room;
  const below = range.getBoundingClientRect().bottom - clear;
  if (below > 0) scroller.scrollTop += below;
}

/** `at` stepped by `by` through `count` hits, wrapping at either end. */
export function stepHit(at: number, count: number, by: 1 | -1): number {
  if (count === 0) return 0;
  if (at === 0) return by === 1 ? 1 : count;
  return ((at - 1 + by + count) % count) + 1;
}
