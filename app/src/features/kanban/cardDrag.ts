/**
 * Where a moved card lands, worked out without a screen: from the columns'
 * boxes for a drag, from the cards' order for a key press, and from the
 * column's whole order for the place the desktop is asked to put it.
 *
 * A place is named by the card it lands above (`before`), never by a count
 * of cards on screen: the screen may show fewer cards than the column holds
 * (a filter, another run's steps), and the desktop counts them all.
 */

/** Where a card lands: above `before`, or at the end when `null`. */
export interface Landing {
  column: string;
  before: string | null;
}

/** One card on screen, top to bottom in its column. */
export interface DropCard {
  id: string;
  top: number;
  bottom: number;
  pinned: boolean;
}

/** One column on screen, with its cards in the order shown. */
export interface DropColumn {
  name: string;
  left: number;
  right: number;
  top: number;
  bottom: number;
  cards: DropCard[];
}

/** A box on screen. */
export interface Box {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

/**
 * The columns cut to the part of them the strip `box` shows. A column the
 * strip has scrolled out of sight takes no drop: the person cannot see where
 * the card would land.
 */
export function visibleColumns(
  columns: readonly DropColumn[],
  box: Box,
): DropColumn[] {
  return columns.flatMap((c) => {
    const left = Math.max(c.left, box.left);
    const right = Math.min(c.right, box.right);
    const top = Math.max(c.top, box.top);
    const bottom = Math.min(c.bottom, box.bottom);
    return left < right && top < bottom
      ? [{ ...c, left, right, top, bottom }]
      : [];
  });
}

/**
 * Which way a card held at (`x`, `y`) turns the strip `box`: -1 back, 1 on,
 * 0 not at all. Only within `edge` inside a side; once the pointer leaves the
 * strip it stops, so a card held over the rail beside it turns nothing.
 */
export function edgeScroll(
  box: Box,
  x: number,
  y: number,
  edge: number,
): -1 | 0 | 1 {
  if (x < box.left || x > box.right || y < box.top || y > box.bottom) return 0;
  if (x < box.left + edge) return -1;
  if (x > box.right - edge) return 1;
  return 0;
}

/** Where a dragged card's ghost is drawn, and how wide. */
export interface GhostBox {
  left: number;
  top: number;
  width: number;
}

/**
 * The ghost of a card held at (`x`, `y`), kept inside `panel`, the board's
 * own box: drawn over the rail or the editor beside the board, it would read
 * as a card that left the board. `width` is the ghost's own width, narrowed
 * when the panel is narrower; `height` its drawn height, `margin` the gap it
 * keeps from the pointer and from the panel's sides.
 */
export function ghostBox(
  panel: Box,
  x: number,
  y: number,
  width: number,
  height: number,
  margin: number,
): GhostBox {
  const room = panel.right - panel.left - 2 * margin;
  const w = Math.max(0, Math.min(width, room));
  const left = clamp(x + margin, panel.left + margin, panel.right - margin - w);
  const top = clamp(
    y + margin,
    panel.top + margin,
    panel.bottom - margin - height,
  );
  return { left, top, width: w };
}

/** `v` held between `lo` and `hi`; `lo` wins when the two cross. */
function clamp(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(v, hi));
}

/**
 * The first card a card not pinned may land above: pinning keeps a card on
 * top (DL-619 item 3), so nothing lands among the pinned cards.
 */
function firstFree<T extends { id: string; pinned: boolean }>(
  cards: readonly T[],
  dragged: string,
  pinned: boolean,
): number {
  if (pinned) return cards.length;
  const at = cards.findIndex((c) => !c.pinned && c.id !== dragged);
  return at === -1 ? cards.length : at;
}

/**
 * Where a card dragged to (`x`, `y`) lands: in the column under the pointer,
 * above the first card whose middle is below it. `null` outside every column,
 * above or below them included, which puts the card back: a card let go
 * over the header must not land in the column under it.
 */
export function dropPlace(
  columns: readonly DropColumn[],
  x: number,
  y: number,
  dragged: string,
): Landing | null {
  const column = columns.find(
    (c) => x >= c.left && x <= c.right && y >= c.top && y <= c.bottom,
  );
  if (column === undefined) return null;
  const draggedPinned = columns
    .flatMap((c) => c.cards)
    .some((c) => c.id === dragged && c.pinned);
  const others = column.cards.filter((c) => c.id !== dragged);
  const floor = firstFree(others, dragged, draggedPinned);
  if (draggedPinned) return { column: column.name, before: null };
  let at = others.findIndex((c) => y < (c.top + c.bottom) / 2);
  if (at === -1) at = others.length;
  at = Math.max(at, floor);
  return { column: column.name, before: others[at]?.id ?? null };
}

/**
 * The place, counted from 0 in the column's whole order, of a card that
 * lands above `before`; the end when `before` is `null` or not in the order.
 * `order` is the column as the desktop keeps it, the card itself taken out
 * before counting.
 */
export function orderPosition(
  order: readonly string[],
  card: string,
  before: string | null,
): number {
  const rest = order.filter((id) => id !== card);
  if (before === null) return rest.length;
  const at = rest.indexOf(before);
  return at === -1 ? rest.length : at;
}

/** The keys that move a focused card, with Alt held. */
export type MoveKey = "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight";

export function isMoveKey(key: string): key is MoveKey {
  return (
    key === "ArrowUp" ||
    key === "ArrowDown" ||
    key === "ArrowLeft" ||
    key === "ArrowRight"
  );
}

/** One column as a key press reads it: its cards in the order shown. */
export interface KeyColumn {
  name: string;
  cards: { id: string; pinned: boolean }[];
}

/**
 * The columns as keys read them: every card each column shows, in order,
 * drawn or not. A column draws only the cards near view, and a key press
 * past the drawn end must land where it would with every card drawn.
 */
export function keyOrder(
  columns: readonly {
    name: string;
    boardCards: readonly { id: string; pinned?: boolean }[];
  }[],
): KeyColumn[] {
  return columns.map((c) => ({
    name: c.name,
    cards: c.boardCards.map((k) => ({ id: k.id, pinned: k.pinned === true })),
  }));
}

/**
 * The columns with card `id` taken out of its place and put at `landing`;
 * unchanged when the card is on none of them.
 */
export function landIn(
  columns: readonly KeyColumn[],
  id: string,
  landing: Landing,
): KeyColumn[] {
  const card = columns.flatMap((c) => c.cards).find((c) => c.id === id);
  if (card === undefined) return [...columns];
  return columns.map((c) => {
    const rest = c.cards.filter((k) => k.id !== id);
    if (c.name !== landing.column) return { ...c, cards: rest };
    const at =
      landing.before === null
        ? -1
        : rest.findIndex((k) => k.id === landing.before);
    rest.splice(at === -1 ? rest.length : at, 0, card);
    return { ...c, cards: rest };
  });
}

/**
 * Where a run of key presses leaves card `id`, each press worked out from
 * where the one before it left the card; `null` when no press led anywhere.
 * A press that leads nowhere from where the card then is moves nothing and
 * the next press goes on from there.
 */
export function keysPlace(
  columns: readonly KeyColumn[],
  id: string,
  keys: readonly MoveKey[],
): Landing | null {
  let now: readonly KeyColumn[] = columns;
  let moved = false;
  for (const key of keys) {
    const landing = keyPlace(now, id, key);
    if (landing === null) continue;
    now = landIn(now, id, landing);
    moved = true;
  }
  if (!moved) return null;
  const column = now.find((c) => c.cards.some((k) => k.id === id));
  if (column === undefined) return null;
  const at = column.cards.findIndex((k) => k.id === id);
  return { column: column.name, before: column.cards[at + 1]?.id ?? null };
}

/**
 * Where a key press moves card `id`: up or down one place in its column, or
 * to the top of the column beside it, under that column's pinned cards. A
 * pinned card only changes column. `null` where the key leads nowhere.
 */
export function keyPlace(
  columns: readonly KeyColumn[],
  id: string,
  key: MoveKey,
): Landing | null {
  const col = columns.findIndex((c) => c.cards.some((card) => card.id === id));
  if (col === -1) return null;
  const cards = columns[col].cards;
  const at = cards.findIndex((c) => c.id === id);
  const pinned = cards[at].pinned;
  if (key === "ArrowLeft" || key === "ArrowRight") {
    const next = columns[col + (key === "ArrowLeft" ? -1 : 1)];
    if (next === undefined) return null;
    const top = firstFree(next.cards, id, pinned);
    return { column: next.name, before: next.cards[top]?.id ?? null };
  }
  if (pinned) return null;
  const floor = firstFree(cards, id, false);
  if (key === "ArrowUp") {
    if (at <= floor) return null;
    return { column: columns[col].name, before: cards[at - 1].id };
  }
  if (at === cards.length - 1) return null;
  return { column: columns[col].name, before: cards[at + 2]?.id ?? null };
}
