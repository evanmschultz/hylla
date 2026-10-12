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
  keyPlace,
  type Landing,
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

/** A drag on screen: where the pointer is and where the card would land. */
export interface Dragging {
  card: KanbanFreeCard;
  x: number;
  y: number;
  landing: Landing | null;
}

interface Press {
  card: KanbanFreeCard;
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
      return {
        name: section.dataset.column ?? "",
        left: box.left,
        right: box.right,
        top: box.top,
        bottom: box.bottom,
        cards: [
          ...section.querySelectorAll<HTMLElement>("[data-board-card-id]"),
        ].map((el) => {
          const r = el.getBoundingClientRect();
          return {
            id: el.dataset.boardCardId ?? "",
            top: r.top,
            bottom: r.bottom,
            pinned: el.hasAttribute("data-pinned"),
          };
        }),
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
 * @param strip the column strip; its sections and cards are read for places
 * @param onMove told where the person put a card; absent, nothing moves
 * @param onNowhere told when a key leads nowhere, in words to say
 */
export function useCardMover(
  strip: RefObject<HTMLElement | null>,
  onMove: ((card: KanbanFreeCard, landing: Landing) => void) | undefined,
  onNowhere: ((words: string) => void) | undefined,
): {
  dragging: Dragging | null;
  onPointerDown: (card: KanbanFreeCard, e: ReactPointerEvent) => void;
  onKey: (card: KanbanFreeCard, e: ReactKeyboardEvent) => void;
  takeClick: () => boolean;
} {
  const press = useRef<Press | null>(null);
  const [dragging, setDragging] = useState<Dragging | null>(null);
  const swallowClick = useRef(false);
  const moveRef = useRef(onMove);
  moveRef.current = onMove;

  const keyColumns = useCallback((): KeyColumn[] => {
    const el = strip.current;
    if (el === null) return [];
    // Every column, seen or scrolled away: a key reaches the next one either way.
    return allColumns(el).map((c) => ({
      name: c.name,
      cards: c.cards.map(({ id, pinned }) => ({ id, pinned })),
    }));
  }, [strip]);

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
    if (swallow) {
      swallowClick.current = true;
      // Only the click this drag ends with; a later one opens as usual.
      setTimeout(() => {
        swallowClick.current = false;
      }, 0);
    }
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
        return;
      }
      p.x = e.clientX;
      p.y = e.clientY;
      const landing = landingAt(p);
      const columns = keyColumns();
      end(true);
      if (landing !== null && !staysPut(columns, p.card, landing))
        moveRef.current?.(p.card, landing);
    };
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
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("keydown", key, true);
    window.addEventListener("touchmove", touchMove, { passive: false });
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("touchmove", touchMove);
      const p = press.current;
      if (p?.timer) clearTimeout(p.timer);
    };
  }, [end, landingAt, lift, keyColumns]);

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
    (card: KanbanFreeCard, e: ReactPointerEvent): void => {
      if (moveRef.current === undefined || e.button !== 0) return;
      if (press.current !== null) end(false);
      const touch = e.pointerType === "touch";
      const p: Press = {
        card,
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
      const landing = keyPlace(keyColumns(), card.id, e.key);
      if (landing === null) {
        onNowhere?.(`“${card.title}” can't move that way.`);
        return;
      }
      moveRef.current(card, landing);
    },
    [keyColumns, onNowhere],
  );

  const takeClick = useCallback((): boolean => {
    if (!swallowClick.current) return false;
    swallowClick.current = false;
    return true;
  }, []);

  return { dragging, onPointerDown, onKey, takeClick };
}
