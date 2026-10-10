/**
 * Whether a card panel's header is folded to its one line (DL-495 item 6).
 *
 * The header is fixed above the card's scrolling body, so on a phone with the
 * keyboard up it takes the room the question needs. Folded, it is ONE line of
 * the same element: the title and an arrow that opens it again. Nothing in it
 * is drawn twice.
 *
 * It folds at once at the reader's first push down the card (a finger moving
 * up, a wheel, a scroll key) or at its up arrow, and to make room while a box
 * is written in: with the phone's keyboard up, or wherever the card leaves
 * the thread and its pinned box too little room, as a short desktop window
 * does, once the person moves into the box or types in it. Focus the card
 * gives its box unasked as it opens leaves the header to be read. A panel too
 * short for the header at all, as on a phone held sideways, keeps it folded
 * from the start (`SHORT_PANEL_PX`).
 *
 * Where the open header leaves the box's pinned area too short to show the
 * line being typed and Send together, it folds whenever the box has focus,
 * focus given unasked and a header the reader opened included: the person
 * always sees what they type and how to send it.
 *
 * The down arrow opens it and keeps it open until the reader folds it again.
 * Folded for writing, it opens when the keyboard goes, or, with no keyboard
 * up, when focus goes back to the card outside the box or what was written is
 * sent; folded by the reader, it stays folded. Focus reaching the card's
 * actions or the status line opens it, so a keyboard or a screen reader is
 * never left on something that is not drawn.
 *
 * Folding never moves the line being read: the body is scrolled by what the
 * header gave up. Folded by the reader at the top of the card, where it cannot
 * scroll that far, the difference is held as room above the text until it
 * scrolls away. Folded or opened for writing, the thread stays where the
 * writer left it on screen while the card settles, so the round trip puts
 * everything back.
 *
 * Only the reader's own scrolling counts. The panel scrolls by itself to keep
 * the typed line in view and to reach a linked question, and a header that
 * answered those would flicker under the typing.
 */

import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { heldFoot } from "./Composer";

const BODY = '[data-testid="kanban-card-body"]';
const HEADER = '[data-slot="card-header"]';
const DOCK = "[data-card-dock]";
/** The header's fold button: pressing it is not the reader reaching the header. */
const HEAD_TOGGLE = "[data-card-head-bar] > [data-fold-press]";
/** A box being typed in: an answer's, a comment's, or a new card's. */
const ANSWER_BOX = "[data-composer] textarea";
/** The form around a box: its "To" row and Send are part of writing it. */
const COMPOSER = "[data-composer]";

/** About four lines of thread: the least the card must leave above its box. */
export const THREAD_MIN_PX = 96;

/**
 * A card panel shorter than this, as on an iPhone held sideways, cannot show
 * its open header, its thread and its reply box together: its header folds to
 * its one line for as long as the panel stays this short, so the reply box is
 * in view. The reader can still open it.
 */
export const SHORT_PANEL_PX = 320;

/**
 * Whether the card, as laid out now, leaves the thread and its pinned box too
 * little room: the thread is shorter than `THREAD_MIN_PX`, or the box no
 * longer fits its own area and scrolls inside it. A card not laid out, as
 * while hidden, says nothing either way.
 */
export function leavesTooLittleRoom(panel: HTMLElement): boolean {
  const body = panel.querySelector(BODY);
  const dock = panel.querySelector(DOCK);
  if (body === null || dock === null || panel.clientHeight === 0) return false;
  return (
    body.clientHeight < THREAD_MIN_PX ||
    dock.scrollHeight > dock.clientHeight + 1
  );
}

/**
 * Whether the box being written in cannot show its last line and Send
 * together, however its pinned area scrolls: the area is shorter than the
 * span from the top of that line to the foot of Send, plus what is held over
 * the box at the area's top (`heldFoot`). The caret is at the end of what is being typed,
 * on that last line. Nothing laid out, as while hidden, says nothing.
 */
export function typedLineOutOfRoom(panel: HTMLElement): boolean {
  const dock = panel.querySelector<HTMLElement>(DOCK);
  const box = document.activeElement;
  if (
    dock === null ||
    !(box instanceof HTMLTextAreaElement) ||
    !box.matches(ANSWER_BOX) ||
    !dock.contains(box) ||
    dock.clientHeight === 0
  )
    return false;
  const style = getComputedStyle(box);
  const b = box.getBoundingClientRect();
  if (b.height === 0) return false;
  const lineTop =
    b.bottom -
    (Number.parseFloat(style.paddingBottom) || 0) -
    (Number.parseFloat(style.lineHeight) || 0);
  const send = box
    .closest(COMPOSER)
    ?.querySelector('[data-composer-send-row] button[type="submit"]');
  const foot = send?.getBoundingClientRect().bottom ?? b.bottom;
  const held =
    heldFoot(box, dock) - dock.getBoundingClientRect().top - dock.clientTop;
  return dock.clientHeight + 1 < foot - lineTop + held;
}

/** A key pressed on one of these is its own, not a scroll of the card. */
const CONTROLS =
  'button, a, summary, input, textarea, select, label, [role="separator"], [role="button"], [contenteditable]';

/** Less than this is a finger settling, not a push. */
const TURN_PX = 4;
/** How long after a touch, wheel or key a scroll still counts as the reader's:
 * a flicked scroll keeps moving after the finger lifts. */
const OWN_SCROLL_MS = 1000;
/** Scrolls this soon after the header moved are the body being put back. */
const SETTLE_MS = 150;
/** No scroll for this long and the body has come to rest. */
const REST_MS = 200;

/** Keys that scroll the card, and which way; Shift turns Space round. */
const SCROLL_KEYS = new Map<string, "up" | "down">([
  ["PageUp", "up"],
  ["Home", "up"],
  ["ArrowUp", "up"],
  ["PageDown", "down"],
  ["End", "down"],
  ["ArrowDown", "down"],
  [" ", "down"],
]);

/** Where the body's first line sits on screen. */
function textTop(body: HTMLElement): number {
  return (body.firstElementChild ?? body).getBoundingClientRect().top;
}

function keyboardUp(): boolean {
  return document.documentElement.dataset.keyboard === "open";
}

function isAnswerBox(panel: HTMLElement, el: EventTarget | null): boolean {
  return (
    el instanceof HTMLElement && el.matches(ANSWER_BOX) && panel.contains(el)
  );
}

/**
 * Whether what is being written in `panel` needs the header's room: the
 * phone's keyboard is up, or the card leaves the thread and the box too
 * little room without it.
 */
function writingNeedsRoom(panel: HTMLElement): boolean {
  return keyboardUp() || leavesTooLittleRoom(panel);
}

/**
 * Why the header is folded: the reader asked, the typing needs the room, or
 * the panel is too short for it at all.
 */
type Folded = "reader" | "typing" | "room";

export interface CardHeader {
  /** Folded to its one line; everything else in it is still read out. */
  hidden: boolean;
  /** The down arrow: opens it and keeps it open. */
  show: () => void;
  /** The up arrow: folds it. */
  hide: () => void;
  /**
   * What was written was sent. With no keyboard up the writing is done, so a
   * header folded for it comes back, and with it the line saying how the send
   * went. With the phone's keyboard still up it stays folded, as it would.
   */
  sent: () => void;
}

/**
 * @param panel the card's panel, once mounted
 * @param cardId the card shown; a new card starts with its header open
 */
export function useCardHeader(
  panel: HTMLElement | null,
  cardId: string | null,
): CardHeader {
  const [folded, setFolded] = useState<Folded | null>(null);
  const hidden = folded !== null;
  // Opened by its arrow: nothing but the arrow folds it again.
  const kept = useRef(false);
  // Where the card's text was on screen before the header moved, so the line
  // under the reader's eye can be put back where it was.
  const textTopBefore = useRef<number | null>(null);
  // Room held above the text, in px, where the body could not scroll back.
  const lead = useRef(0);
  // Whether the body scrolled before the header moved: a card that does not
  // is read whole, and holding room above it would leave a gap for good.
  const scrolledBefore = useRef(false);
  const settleUntil = useRef(0);
  // Whether the header is folding or opening for writing: never held room
  // above the text, which the writer would see as the thread jumping.
  const forWriting = useRef(false);
  // The body's scroll once folded for writing, kept while the card settles:
  // the box's own area resizes a frame later as its rows rearrange for the
  // room, and WebKit pulls the body's scroll back the moment it is briefly
  // taller.
  const keptTop = useRef<number | null>(null);

  /** Notes where things are as the header moves `was` → `next`. */
  const noteBefore = useCallback(
    (was: Folded | null, next: Folded | null) => {
      const body = panel?.querySelector<HTMLElement>(BODY);
      forWriting.current = next === "typing" || was === "typing";
      textTopBefore.current = body == null ? null : textTop(body);
      scrolledBefore.current =
        body != null && body.scrollHeight > body.clientHeight;
    },
    [panel],
  );

  const flip = useCallback(
    (next: Folded | null) => {
      setFolded((was) => {
        // Already folded, it stays folded for the reason it first was: a
        // swipe while typing is reading on, not asking it to stay away.
        if (was !== null && next !== null) return was;
        if (was === next) return was;
        noteBefore(was, next);
        return next;
      });
    },
    [noteBefore],
  );
  const fold = useCallback(
    (why: Folded) => {
      if (!kept.current) flip(why);
    },
    [flip],
  );
  /**
   * Folds for the writing where the line being typed and Send cannot both
   * show with the header open, even one the reader opened: what they type
   * must stay in sight. Kept, it opens again when the writing is done.
   */
  const foldIfTypingHidden = useCallback(
    (panel: HTMLElement): boolean => {
      if (!typedLineOutOfRoom(panel)) return false;
      flip("typing");
      return true;
    },
    [flip],
  );
  /** Opens a header folded only for writing; one the reader folded stays. */
  const doneWriting = useCallback(
    () =>
      setFolded((was) => {
        if (was !== "typing") return was;
        noteBefore(was, null);
        return null;
      }),
    [noteBefore],
  );

  // biome-ignore lint/correctness/useExhaustiveDependencies: a new card resets it.
  useEffect(() => {
    setFolded(null);
    kept.current = false;
    textTopBefore.current = null;
    forWriting.current = false;
  }, [cardId]);

  // A panel too short for its open header keeps it folded while it stays
  // that short; it opens again once there is room, as when the phone is
  // turned upright. The panel's height does not change as the header folds,
  // so this never flips back and forth. A new card is measured again.
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new card is measured again.
  useEffect(() => {
    if (panel === null) return;
    const check = () => {
      const height = panel.clientHeight;
      if (height === 0) return;
      if (height < SHORT_PANEL_PX) {
        if (!kept.current) flip("room");
        return;
      }
      setFolded((was) => {
        if (was !== "room") return was;
        const body = panel.querySelector<HTMLElement>(BODY);
        textTopBefore.current = body == null ? null : textTop(body);
        return null;
      });
    };
    check();
    const watch =
      typeof ResizeObserver === "undefined" ? null : new ResizeObserver(check);
    watch?.observe(panel);
    return () => watch?.disconnect();
  }, [panel, flip, cardId]);

  /** Gives back the room held above the text, keeping the text where it is. */
  const dropLead = useCallback((body: HTMLElement) => {
    if (lead.current === 0) return;
    const was = lead.current;
    lead.current = 0;
    body.style.paddingTop = "";
    body.scrollTop = Math.max(0, body.scrollTop - was);
  }, []);

  // The header folding hands its height to the body, which would slide the
  // text up by that much; the body is scrolled back by the same amount, so the
  // line being read stays where it is. Before paint, so nothing is seen to
  // jump.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs when the header moved.
  useLayoutEffect(() => {
    const was = textTopBefore.current;
    const writing = forWriting.current;
    textTopBefore.current = null;
    forWriting.current = false;
    keptTop.current = null;
    const body = panel?.querySelector<HTMLElement>(BODY);
    if (body == null || was === null) return;
    settleUntil.current = performance.now() + SETTLE_MS;
    if (!hidden) dropLead(body);
    if (writing) {
      // Where the body cannot scroll that far, as far as it can.
      body.scrollTop = Math.max(0, body.scrollTop + textTop(body) - was);
      // Only while folding for the writing: opened again, the card may then
      // scroll on purpose, to the line saying a reply was sent.
      if (hidden) keptTop.current = body.scrollTop;
      return;
    }
    const moved = textTop(body) - was;
    if (moved === 0) return;
    const want = body.scrollTop + moved;
    if (want < 0 && folded === "reader" && scrolledBefore.current) {
      // The top of a card being read down: the body cannot scroll back that
      // far, so the text is held down by the difference instead.
      lead.current = -want;
      body.style.paddingTop = "";
      const base = Number.parseFloat(getComputedStyle(body).paddingTop) || 0;
      body.style.paddingTop = `${base + lead.current}px`;
      body.scrollTop = 0;
      return;
    }
    body.scrollTop = want;
  }, [hidden, panel]);

  useEffect(() => {
    if (panel === null) return;
    let ownScrollUntil = 0;
    let ownWay: "up" | "down" | null = null;
    let touchY: number | null = null;
    let rest: ReturnType<typeof setTimeout> | null = null;
    const own = (way: "up" | "down") => {
      ownWay = way;
      ownScrollUntil = performance.now() + OWN_SCROLL_MS;
      // The reader scrolling is theirs to keep.
      keptTop.current = null;
    };
    const body = () => panel.querySelector<HTMLElement>(BODY);
    let lastTop = body()?.scrollTop ?? 0;

    const onScroll = (e: Event) => {
      const el = body();
      if (el === null || e.target !== el) return;
      // Once: the browser's own pull is one scroll.
      const kept = keptTop.current;
      keptTop.current = null;
      if (kept !== null && performance.now() < settleUntil.current) {
        // Put back where the writer left it; where the body can no longer
        // scroll that far, as much as it can.
        if (Math.abs(el.scrollTop - kept) > 1) el.scrollTop = kept;
        lastTop = el.scrollTop;
        return;
      }
      const top = el.scrollTop;
      const by = top - lastTop;
      lastTop = top;
      // Once the body rests past the room held above the text, the room goes
      // without anything on screen moving.
      if (rest !== null) clearTimeout(rest);
      rest = setTimeout(() => {
        rest = null;
        if (lead.current > 0 && el.scrollTop >= lead.current) {
          dropLead(el);
          lastTop = el.scrollTop;
        }
      }, REST_MS);
      const now = performance.now();
      if (now < settleUntil.current || now > ownScrollUntil) return;
      if (by >= TURN_PX && ownWay === "down") fold("reader");
    };

    const onWheel = (e: WheelEvent) => {
      if (e.deltaY === 0) return;
      own(e.deltaY > 0 ? "down" : "up");
      // The wheel's first push down folds it, as a finger's does.
      if (e.deltaY >= TURN_PX) fold("reader");
    };
    const onTouchStart = (e: TouchEvent) => {
      touchY = e.touches[0]?.clientY ?? null;
    };
    const onTouchMove = (e: TouchEvent) => {
      const y = e.touches[0]?.clientY;
      if (touchY === null || y === undefined) return;
      if (Math.abs(y - touchY) < TURN_PX) return;
      // A finger moving up the screen reads on down the card: the first such
      // push folds the header, before anything has scrolled.
      const way = y < touchY ? "down" : "up";
      own(way);
      touchY = y;
      if (way === "down") fold("reader");
    };
    const onTouchEnd = () => {
      // A flick keeps moving the way it was going.
      if (ownWay !== null) own(ownWay);
      touchY = null;
    };
    const onKeyDown = (e: KeyboardEvent) => {
      // On a control these keys are its own: End in a text box moves the
      // caret. Neither scrolls the card.
      const onControl =
        e.target instanceof Element && e.target.closest(CONTROLS) !== null;
      const way = SCROLL_KEYS.get(e.key);
      if (onControl || way === undefined) return;
      own(e.key === " " && e.shiftKey ? "up" : way);
    };
    const onPointerDown = (e: PointerEvent) => {
      // A press on the body itself is a press on its scrollbar, which says
      // nothing of the way until it moves; read as the reader's, both ways.
      if (e.target === body()) own("down");
    };

    // When the person last pressed, clicked or tapped in the card. Focus a
    // card gives its box unasked as it opens is not them starting to write,
    // and the header they came to read stays.
    let movedAt = Number.NEGATIVE_INFINITY;
    const onOwnMove = () => {
      movedAt = performance.now();
    };
    // Whether the press now held down began in the box's form. WebKit gives
    // a pressed button no focus: it hands focus to the card itself, which is
    // not the writer leaving. Opening the header then would move Send from
    // under the pointer before the release, and the press would send nothing.
    let pressInComposer = false;
    const onPressStart = (e: PointerEvent) => {
      pressInComposer =
        e.target instanceof Element && e.target.closest(COMPOSER) !== null;
    };
    const onPressEnd = () => {
      pressInComposer = false;
    };

    const onFocusIn = (e: FocusEvent) => {
      const el = e.target;
      if (!(el instanceof HTMLElement)) return;
      if (isAnswerBox(panel, el)) {
        // A box given focus where it cannot be seen, even unasked, would
        // take keys typed out of sight.
        if (foldIfTypingHidden(panel)) return;
        const theirs = performance.now() - movedAt < OWN_SCROLL_MS;
        if (keyboardUp() || (theirs && leavesTooLittleRoom(panel)))
          fold("typing");
        return;
      }
      // Focus on the header's own controls, the card's actions among them,
      // opens it: nobody is left focused on something they cannot see. The
      // arrow is drawn either way.
      if (el.closest(HEADER) !== null && el.closest(HEAD_TOGGLE) === null) {
        flip(null);
        return;
      }
      // With no keyboard to go away, focus going back to the card, the thread
      // or the card itself, is the writer done for now. The box's own "To"
      // row and Send are still the writing.
      if (keyboardUp() || el.closest(COMPOSER) !== null) return;
      // The card taking the focus of a press in the box's form is WebKit's
      // doing, not the writer's.
      if (el === panel && pressInComposer) return;
      doneWriting();
    };
    // On the next frame, never inside the event: React has not yet read the
    // key just typed, and a render made here puts the box's old text back
    // over it, so the key is lost.
    let typedFrame = 0;
    // Judged once the box has grown with the key: a line that wraps or an
    // Enter can take Send out of sight with no other change.
    const onInput = (e: Event) => {
      if (!isAnswerBox(panel, e.target)) return;
      if (typedFrame !== 0) return;
      typedFrame = requestAnimationFrame(() => {
        typedFrame = 0;
        // Focus may have moved on in that frame, to a control in the header.
        if (!isAnswerBox(panel, document.activeElement)) return;
        if (foldIfTypingHidden(panel)) return;
        if (writingNeedsRoom(panel)) fold("typing");
      });
    };

    // The keyboard is known a moment after the box takes focus, and can go
    // away with the box still focused. Folded only for typing, the header
    // opens again when the keyboard goes; folded by the reader, it stays.
    const keyboard = new MutationObserver(() => {
      if (!keyboardUp()) doneWriting();
      else if (isAnswerBox(panel, document.activeElement)) fold("typing");
    });
    keyboard.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-keyboard"],
    });
    // The box takes focus as the card opens, before anything here listens:
    // with the keyboard up the typing needs the room; without, it was not
    // the person's doing.
    if (keyboardUp() && isAnswerBox(panel, document.activeElement))
      fold("typing");

    // Scroll does not bubble, so it is caught on the way down. A press is
    // caught on the way down too, ahead of the control that moves focus.
    panel.addEventListener("scroll", onScroll, true);
    panel.addEventListener("pointerdown", onOwnMove, true);
    panel.addEventListener("pointerdown", onPressStart, true);
    // A press can be let go anywhere on the page.
    document.addEventListener("pointerup", onPressEnd, true);
    document.addEventListener("pointercancel", onPressEnd, true);
    panel.addEventListener("keydown", onOwnMove, true);
    panel.addEventListener("click", onOwnMove, true);
    panel.addEventListener("wheel", onWheel, { passive: true });
    panel.addEventListener("touchstart", onTouchStart, { passive: true });
    panel.addEventListener("touchmove", onTouchMove, { passive: true });
    panel.addEventListener("touchend", onTouchEnd, { passive: true });
    panel.addEventListener("touchcancel", onTouchEnd, { passive: true });
    panel.addEventListener("pointerdown", onPointerDown);
    panel.addEventListener("keydown", onKeyDown);
    panel.addEventListener("focusin", onFocusIn);
    panel.addEventListener("input", onInput);
    return () => {
      if (typedFrame !== 0) cancelAnimationFrame(typedFrame);
      if (rest !== null) clearTimeout(rest);
      keyboard.disconnect();
      panel.removeEventListener("scroll", onScroll, true);
      panel.removeEventListener("pointerdown", onOwnMove, true);
      panel.removeEventListener("pointerdown", onPressStart, true);
      document.removeEventListener("pointerup", onPressEnd, true);
      document.removeEventListener("pointercancel", onPressEnd, true);
      panel.removeEventListener("keydown", onOwnMove, true);
      panel.removeEventListener("click", onOwnMove, true);
      panel.removeEventListener("wheel", onWheel);
      panel.removeEventListener("touchstart", onTouchStart);
      panel.removeEventListener("touchmove", onTouchMove);
      panel.removeEventListener("touchend", onTouchEnd);
      panel.removeEventListener("touchcancel", onTouchEnd);
      panel.removeEventListener("pointerdown", onPointerDown);
      panel.removeEventListener("keydown", onKeyDown);
      panel.removeEventListener("focusin", onFocusIn);
      panel.removeEventListener("input", onInput);
    };
  }, [panel, flip, fold, foldIfTypingHidden, dropLead, doneWriting]);

  const show = useCallback(() => {
    kept.current = true;
    flip(null);
  }, [flip]);
  const hide = useCallback(() => {
    kept.current = false;
    flip("reader");
  }, [flip]);
  const sent = useCallback(() => {
    if (!keyboardUp()) doneWriting();
  }, [doneWriting]);
  return { hidden, show, hide, sent };
}
