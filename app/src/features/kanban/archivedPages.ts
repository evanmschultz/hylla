/**
 * What the Archived lane has read of the desktop's pages. Pages run newest
 * archive first and each names where the next starts; a card archived
 * elsewhere always comes in at the top. So when more than a page is archived
 * at once, the top read again ends above the cards read earlier, and the
 * cards between would be passed over for good if "Show more" carried on
 * from where it had got to. This keeps each stretch not yet read, in the
 * lane's order, until it is.
 */

import type { KanbanArchivedPage, KanbanFreeCard } from "@/lib/hylla";

/**
 * Where a stretch not yet read starts, and the card just above it, so what
 * it brings is drawn below that card.
 */
export interface Unread {
  cursor: string;
  after: string | null;
}

/**
 * The cards read, in the lane's order; how many the lane holds; and the
 * stretches not read, top first. The first is what "Show more" reads.
 */
export interface ArchivedRead {
  cards: KanbanFreeCard[];
  total: number | null;
  unread: Unread[];
}

export const NOTHING_READ: ArchivedRead = {
  cards: [],
  total: null,
  unread: [],
};

/**
 * The lane with one more page in it: the top (`from` null) or the first
 * stretch. Each new card goes below the card the page had just above it, so
 * the order is the desktop's however the stretches were read.
 */
export function withPage(
  read: ArchivedRead,
  from: Unread | null,
  page: KanbanArchivedPage,
): ArchivedRead {
  const cards = [...read.cards];
  const listed = new Set(cards.map((c) => c.id));
  let above = from === null ? null : from.after;
  // `reached`: the page came to cards read before. `passed`: it went on
  // beyond them into the stretch below, which it has started to read.
  let reached = false;
  let passed = false;
  for (const card of page.cards) {
    if (listed.has(card.id)) {
      reached = true;
      above = card.id;
      continue;
    }
    if (reached) passed = true;
    const at = above === null ? 0 : cards.findIndex((c) => c.id === above) + 1;
    // A card above that has since left would put this one on top; below
    // everything read is nearer where it belongs.
    cards.splice(above !== null && at === 0 ? cards.length : at, 0, card);
    listed.add(card.id);
    above = card.id;
  }
  // A page from a stretch dropped meanwhile changes only the cards.
  const stale = from !== null && !read.unread.includes(from);
  if (stale) return { cards, total: page.total, unread: read.unread };
  const rest =
    from === null ? read.unread : read.unread.filter((u) => u !== from);
  const last = page.cards[page.cards.length - 1]?.id ?? null;
  let unread: Unread[];
  if (page.next === null) {
    // The page ran to the bottom of the lane: everything is read.
    unread = [];
  } else {
    const here = { cursor: page.next, after: last };
    if (!reached) unread = [here, ...rest];
    else if (passed) unread = [here, ...rest.slice(1)];
    else unread = rest;
  }
  return { cards, total: page.total, unread };
}

/**
 * The lane without a card that left it. A stretch drawn below that card is
 * drawn below the one above it now.
 */
export function without(read: ArchivedRead, id: string): ArchivedRead {
  const at = read.cards.findIndex((c) => c.id === id);
  if (at === -1) return read;
  const above = at === 0 ? null : read.cards[at - 1].id;
  return {
    cards: read.cards.filter((c) => c.id !== id),
    total: read.total === null ? null : Math.max(0, read.total - 1),
    unread: read.unread.map((u) =>
      u.after === id ? { ...u, after: above } : u,
    ),
  };
}
