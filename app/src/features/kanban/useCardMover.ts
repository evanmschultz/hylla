/**
 * Moving a board card by hand: a mouse drags at once, a finger after a long
 * press (DL-531 item 2), and Alt with an arrow key moves the focused card.
 * Held at a side of the column strip, a dragged card scrolls the strip to the
 * next column (DL-574 item 7).
 *
 * Every place is read from the screen as the pointer moves, never kept from
 * the start of the drag: the board may read itself again mid-drag, and the
 * cards it shows then are where the card lands.
 */

import type { KanbanFreeCard } from "@/lib/hylla";
import {
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type RefObject,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import {
  type DropColumn,
  dropPlace,
  edgeScroll,
  isMoveKey,
  type KeyColumn,
  keysPlace,
  type Landing,
  type MoveKey,
  visibleColumns,
} from "./cardDrag";

/** How far a mouse moves before a press becomes a drag. */
const MOUSE_SLOP = 6;
/** How far a finger may wander during the long press; further is a scroll. */
const TOUCH_SLOP = 10;
/** How long a finger holds still before the card lifts. */
const LONG_PRESS_MS = 450;
/** How near a side of the strip a held card scrolls it. */
const EDGE = 48;
/** How far the strip scrolls each tick while a card is held at its side. */
const EDGE_STEP = 18;
const EDGE_TICK_MS = 30;
/**
 * How long after a press ends its click is still taken as the press's: on
 * the phone WebKit sends it well after the finger lifts, past the next task.
 */
const CLICK_AFTER_DRAG_MS = 700;

/**
 * A press let go with no drag, until its click comes or the time runs out.
 * The board may redraw during the press, so that click can land on another
 * tile, on the column, or on the card drawn open; it is the press's own and
 * reaches nothing.
 */
interface Tap {
  /** Opens the card the press began on, on the click; null once open. */
  open: (() => void) | null;
  until: number;
}

/** A drag on screen: where the pointer is and where the card would land. */
export interface Dragging {
  card: KanbanFreeCard;
  x: number;
  y: number;
  landing: Landing | null;
}

interface Press {
  card: KanbanFreeCard;
  /** The tile's button the press began on. */
  opener: HTMLButtonElement;
  /** Ctrl or Cmd held as it began. */
  modified: boolean;
  pointerId: number;
  touch: boolean;
  x0: number;
  y0: number;
  x: number;
  y: number;
  active: boolean;
  timer: ReturnType<typeof setTimeout> | null;
}

/**
 * The columns as the screen lays them out now, the Archived lane left out,
 * each cut to the part the strip shows.
 */
function readColumns(strip: HTMLElement): DropColumn[] {
  return visibleColumns(allColumns(strip), strip.getBoundingClientRect());
}

function allColumns(strip: HTMLElement): DropColumn[] {
  return [...strip.querySelectorAll<HTMLElement>("section[data-column]")].map(
    (section) => {
      const box = section.getBoundingClientRect();
      const cards = [
        ...section.querySelectorAll<HTMLElement>("[data-board-card-id]"),
      ].map((el) => {
        const r = el.getBoundingClientRect();
        return {
          id: el.dataset.boardCardId ?? "",
          top: r.top,
          bottom: r.bottom,
          pinned: el.hasAttribute("data-pinned"),
        };
      });
      // A column draws only its first cards. The first one it does not draw
      // takes everything below them, so a card put there lands above it,
      // where the person put it, not at the column's very end.
      const next = section.dataset.nextCardId;
      if (next !== undefined) {
        cards.push({
          id: next,
          top: cards[cards.length - 1]?.bottom ?? box.top,
          bottom: Number.POSITIVE_INFINITY,
          pinned: section.hasAttribute("data-next-pinned"),
        });
      }
      return {
        name: section.dataset.column ?? "",
        left: box.left,
        right: box.right,
        top: box.top,
        bottom: box.bottom,
        cards,
      };
    },
  );
}

/** Whether `landing` leaves the card where it already is. */
function staysPut(
  columns: readonly KeyColumn[],
  card: KanbanFreeCard,
  landing: Landing,
): boolean {
  if (landing.column !== card.column) return false;
  // A pinned card has no place of its own among the pinned (DL-619 item 3).
  if (card.pinned === true) return true;
  const cards = columns.find((c) => c.name === card.column)?.cards ?? [];
  const at = cards.findIndex((c) => c.id === card.id);
  if (at === -1) return false;
  return (cards[at + 1]?.id ?? null) === landing.before;
}

/**
 * How a move ended: `moved` with the board read after it on screen,
 * `refused` when the card did not move, `unread` when it moved but the board
 * could not be read again, so the screen is not where the card now is.
 */
export type MoveOutcome = "moved" | "refused" | "unread";

/**
 * Told where the person put a card. A promise says when the move is done,
 * and how it ended. Nothing returned, the move is not waited on.
 */
export type MoveCard = (
  card: KanbanFreeCard,
  landing: Landing,
) => Promise<MoveOutcome> | undefined;

/**
 * Key presses on one card, made as one move: one write and one line in the
 * card's thread for where they leave it, never one per press.
 */
interface Burst {
  id: string;
  keys: MoveKey[];
}

/**
 * How long the keys rest before a run of presses is made as one move. Short
 * enough that a single press feels made at once.
 */
const KEYS_REST_MS = 300;

/** "1 press", "3 presses". */
function presses(n: number): string {
  return `${n} press${n === 1 ? "" : "es"}`;
}

/** Presses not yet made, counted over every card. */
function pressCount(queue: readonly Burst[]): number {
  return queue.reduce((n, b) => n + b.keys.length, 0);
}

/**
 * @param strip the column strip; its sections and cards are read for places
 * @param order every column's cards in the order shown, drawn or not
 *   (`keyOrder`): where key presses move a card. Read only when a key or a
 *   drop needs it, so a drag's every frame does not build it.
 * @param onMove told where the person put a card; absent, nothing moves
 * @param onSay told what a key press did when no move says it, in words to say
 * @param cards the board's cards as read now: presses made after a move are
 *   worked out from the card as it is after that move
 * @param onTap told, when a press with no drag is let go, the card the press
 *   began on and its tile's button (with Ctrl or Cmd held, on its click);
 *   absent, the tile's own click opens it
 */
export function useCardMover(
  strip: RefObject<HTMLElement | null>,
  order: () => readonly KeyColumn[],
  onMove: MoveCard | undefined,
  onSay: ((words: string) => void) | undefined,
  cards: readonly KanbanFreeCard[] = [],
  onTap?: (card: KanbanFreeCard, opener: HTMLButtonElement) => void,
): {
  dragging: Dragging | null;
  onPointerDown: (
    card: KanbanFreeCard,
    e: ReactPointerEvent<HTMLButtonElement>,
  ) => void;
  onKey: (card: KanbanFreeCard, e: ReactKeyboardEvent) => void;
  takeClick: () => boolean;
  /** Where the key presses not yet made would leave their card. */
  planned: Landing | null;
} {
  const press = useRef<Press | null>(null);
  const [dragging, setDragging] = useState<Dragging | null>(null);
  // Until when the click a drag ends with opens nothing; 0 when no drag ended.
  const swallowClick = useRef(0);
  const tap = useRef<Tap | null>(null);
  const tapRef = useRef(onTap);
  tapRef.current = onTap;
  const moveRef = useRef(onMove);
  moveRef.current = onMove;
  const sayRef = useRef(onSay);
  sayRef.current = onSay;
  const cardsRef = useRef(cards);
  cardsRef.current = cards;
  // A move on its way, and the key presses not yet made: every press counts,
  // and a run of them on one card is made as one move once the keys rest and
  // no move is on its way.
  const inFlight = useRef(false);
  const queue = useRef<Burst[]>([]);
  const resting = useRef(true);
  const restTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  // Where the presses not yet made will leave their card, drawn as a drop is.
  const [planned, setPlanned] = useState<Landing | null>(null);
  // Bumped when a move is done, so the presses waiting go once the board read
  // after it is drawn.
  const [settled, setSettled] = useState(0);

  const orderRef = useRef(order);
  orderRef.current = order;
  // Every column, seen or scrolled away, and every card, drawn or not: a key
  // reaches the next column either way, and past a column's drawn end.
  const keyColumns = useCallback(
    (): readonly KeyColumn[] => orderRef.current(),
    [],
  );

  /** Drops every press not yet made, and says why. */
  const dropQueue = useCallback((why: string): void => {
    const dropped = pressCount(queue.current);
    queue.current = [];
    setPlanned(null);
    if (dropped > 0) sayRef.current?.(`${presses(dropped)} not made: ${why}`);
  }, []);

  /** Hands one move on; a promise holds the presses after it until it is done. */
  const send = useCallback(
    (card: KanbanFreeCard, landing: Landing): void => {
      const done = moveRef.current?.(card, landing);
      if (!(done instanceof Promise)) return;
      inFlight.current = true;
      const finish = (outcome: MoveOutcome): void => {
        inFlight.current = false;
        // Not moved, or moved where the screen cannot show: the presses after
        // it would start from the wrong place, so they are dropped and the
        // person is told which it was.
        if (outcome === "refused") dropQueue(`“${card.title}” did not move.`);
        else if (outcome === "unread")
          dropQueue(
            `“${card.title}” moved, but the board could not be read again.`,
          );
        else setSettled((n) => n + 1);
      };
      done.then(finish, () => finish("refused"));
    },
    [dropQueue],
  );

  /**
   * Makes the presses on the first card waiting as one move, once the keys
   * rest and no move is on its way; presses on another card wait for it.
   */
  const flush = useCallback((): void => {
    while (!inFlight.current && resting.current && queue.current.length > 0) {
      const burst = queue.current.shift() as Burst;
      const card = cardsRef.current.find((c) => c.id === burst.id);
      if (card === undefined) {
        queue.current.unshift(burst);
        dropQueue("the card is no longer on the board.");
        return;
      }
      const columns = keyColumns();
      const landing = keysPlace(columns, card.id, burst.keys);
      if (landing === null) {
        setPlanned(null);
        sayRef.current?.(`“${card.title}” can't move that way.`);
        continue;
      }
      if (staysPut(columns, card, landing)) {
        setPlanned(null);
        sayRef.current?.(`“${card.title}” is back where it was.`);
        continue;
      }
      setPlanned(null);
      send(card, landing);
    }
  }, [keyColumns, send, dropQueue]);

  // A move is done and its board drawn: the presses made meanwhile go.
  useEffect(() => {
    if (settled > 0) flush();
  }, [settled, flush]);

  useEffect(
    () => () => {
      if (restTimer.current !== null) clearTimeout(restTimer.current);
    },
    [],
  );

  const landingAt = useCallback(
    (p: Press): Landing | null => {
      const el = strip.current;
      return el === null
        ? null
        : dropPlace(readColumns(el), p.x, p.y, p.card.id);
    },
    [strip],
  );

  const end = useCallback((swallow: boolean): void => {
    const p = press.current;
    if (p?.timer) clearTimeout(p.timer);
    press.current = null;
    setDragging(null);
    // Only the click this drag ends with, which WebKit sends a while after a
    // finger lifts; the next press, or the time running out, ends it.
    if (swallow) swallowClick.current = performance.now() + CLICK_AFTER_DRAG_MS;
  }, []);

  const lift = useCallback(
    (p: Press): void => {
      p.active = true;
      setDragging({ card: p.card, x: p.x, y: p.y, landing: landingAt(p) });
    },
    [landingAt],
  );

  useEffect(() => {
    const move = (e: PointerEvent): void => {
      const p = press.current;
      if (p === null || e.pointerId !== p.pointerId) return;
      p.x = e.clientX;
      p.y = e.clientY;
      if (!p.active) {
        const far = Math.hypot(p.x - p.x0, p.y - p.y0);
        if (p.touch) {
          // A finger that moves before the press is long is scrolling.
          if (far > TOUCH_SLOP) end(false);
          return;
        }
        if (far > MOUSE_SLOP) lift(p);
        return;
      }
      setDragging({ card: p.card, x: p.x, y: p.y, landing: landingAt(p) });
    };
    const up = (e: PointerEvent): void => {
      const p = press.current;
      if (p === null || e.pointerId !== p.pointerId) return;
      if (!p.active) {
        end(false);
        const onOpen = tapRef.current;
        if (onOpen === undefined) return;
        const open = () => onOpen(p.card, p.opener);
        const until = performance.now() + CLICK_AFTER_DRAG_MS;
        // With Ctrl or Cmd held it waits for its click, as a click opens
        // it: Ctrl on a Mac makes a context menu and no click.
        if (p.modified || e.ctrlKey || e.metaKey) {
          tap.current = { open, until };
          return;
        }
        // Opened now, not on the click: a board read that reorders the
        // column moves the pressed tile's node, and WebKit then sends no
        // click. The click, if one comes, would land on the card drawn
        // open, so it is swallowed.
        tap.current = { open: null, until };
        open();
        return;
      }
      p.x = e.clientX;
      p.y = e.clientY;
      const landing = landingAt(p);
      const columns = keyColumns();
      end(true);
      if (landing === null || staysPut(columns, p.card, landing)) return;
      // A drop is a place on screen, which the move on its way will change.
      if (inFlight.current || queue.current.length > 0) {
        sayRef.current?.(
          "Still moving the last card, so this one stayed put. Try again in a moment.",
        );
        return;
      }
      send(p.card, landing);
    };
    // A cancelled press opens nothing, even with the pointer still: the
    // browser cancels a finger's press when it starts to scroll, often
    // before any move it reports, so a cancel cannot tell a tap from a scroll.
    const cancel = (e: PointerEvent): void => {
      const p = press.current;
      if (p === null || e.pointerId !== p.pointerId) return;
      end(p.active);
    };
    const key = (e: KeyboardEvent): void => {
      if (e.key !== "Escape" || press.current?.active !== true) return;
      e.preventDefault();
      end(true);
    };
    // Once a card is lifted by a finger, the page must not scroll under it.
    const touchMove = (e: TouchEvent): void => {
      if (press.current?.active === true) e.preventDefault();
    };
    // Any new press, on a tile or not, comes after the last tap's click.
    const anyDown = (): void => {
      tap.current = null;
    };
    // A tap's click, wherever it lands, reaches nothing; for a press still
    // waiting for it, it opens the card the press began on. A click with no
    // count is a key's or a screen reader's: the tile it reaches opens itself.
    const click = (e: MouseEvent): void => {
      const t = tap.current;
      if (t === null || e.detail === 0) return;
      tap.current = null;
      if (performance.now() >= t.until) return;
      e.stopPropagation();
      e.preventDefault();
      t.open?.();
    };
    // On the phone WebKit sends a tap's mouse presses with its click, after
    // the lift: once the card is open they would focus its reply box.
    const tapMouse = (e: MouseEvent): void => {
      const t = tap.current;
      if (t === null || t.open !== null || e.detail === 0) return;
      if (performance.now() >= t.until) return;
      e.stopPropagation();
      e.preventDefault();
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("keydown", key, true);
    window.addEventListener("touchmove", touchMove, { passive: false });
    window.addEventListener("pointerdown", anyDown, true);
    window.addEventListener("click", click, true);
    window.addEventListener("mousedown", tapMouse, true);
    window.addEventListener("mouseup", tapMouse, true);
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("touchmove", touchMove);
      window.removeEventListener("pointerdown", anyDown, true);
      window.removeEventListener("click", click, true);
      window.removeEventListener("mousedown", tapMouse, true);
      window.removeEventListener("mouseup", tapMouse, true);
      const p = press.current;
      if (p?.timer) clearTimeout(p.timer);
    };
  }, [end, landingAt, lift, keyColumns, send]);

  // Held at a side of the strip, the card scrolls it on to the next column.
  const active = dragging !== null;
  useEffect(() => {
    if (!active) return;
    const tick = setInterval(() => {
      const p = press.current;
      const el = strip.current;
      if (p === null || el === null) return;
      const way = edgeScroll(el.getBoundingClientRect(), p.x, p.y, EDGE);
      if (way === 0) return;
      el.scrollLeft += way * EDGE_STEP;
      setDragging({ card: p.card, x: p.x, y: p.y, landing: landingAt(p) });
    }, EDGE_TICK_MS);
    return () => clearInterval(tick);
  }, [active, strip, landingAt]);

  const onPointerDown = useCallback(
    (card: KanbanFreeCard, e: ReactPointerEvent<HTMLButtonElement>): void => {
      if (moveRef.current === undefined || e.button !== 0) return;
      // A new press: whatever click the last drag ended with has come or gone.
      swallowClick.current = 0;
      if (press.current !== null) end(false);
      const touch = e.pointerType === "touch";
      const p: Press = {
        card,
        opener: e.currentTarget,
        modified: e.ctrlKey || e.metaKey,
        pointerId: e.pointerId,
        touch,
        x0: e.clientX,
        y0: e.clientY,
        x: e.clientX,
        y: e.clientY,
        active: false,
        timer: null,
      };
      if (touch) {
        p.timer = setTimeout(() => {
          if (press.current === p) lift(p);
        }, LONG_PRESS_MS);
      }
      press.current = p;
    },
    [end, lift],
  );

  const onKey = useCallback(
    (card: KanbanFreeCard, e: ReactKeyboardEvent): void => {
      if (!e.altKey || !isMoveKey(e.key) || moveRef.current === undefined)
        return;
      e.preventDefault();
      const last = queue.current[queue.current.length - 1];
      if (last?.id === card.id) last.keys.push(e.key);
      else queue.current.push({ id: card.id, keys: [e.key] });
      const burst = queue.current[queue.current.length - 1] as Burst;
      // Drawn where the presses so far would leave it, from the screen as it
      // is; once a move on its way lands, the board drawn after it decides.
      const columns = keyColumns();
      const landing = keysPlace(columns, card.id, burst.keys);
      const shown =
        landing !== null && !staysPut(columns, card, landing) ? landing : null;
      setPlanned(inFlight.current ? null : shown);
      if (burst.keys.length > 1)
        sayRef.current?.(
          `Moving “${card.title}”: ${presses(burst.keys.length)} so far.`,
        );
      // Every press puts the move off until the keys rest.
      resting.current = false;
      if (restTimer.current !== null) clearTimeout(restTimer.current);
      restTimer.current = setTimeout(() => {
        restTimer.current = null;
        resting.current = true;
        flush();
      }, KEYS_REST_MS);
    },
    [keyColumns, flush],
  );

  const takeClick = useCallback((): boolean => {
    const until = swallowClick.current;
    swallowClick.current = 0;
    // A click a tile handles itself ends any tap still waiting for its own.
    tap.current = null;
    return performance.now() < until;
  }, []);

  return { dragging, onPointerDown, onKey, takeClick, planned };
}
