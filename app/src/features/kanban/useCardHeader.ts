/**
 * Whether a card panel's header is folded to its one line (DL-495 item 6).
 *
 * The header is the card's one bar, fixed above its scrolling body (DL-607).
 * Folded, the title is one line cut short; opened, the title shows whole with
 * where the card is. A card opens with it folded, and only the person opens
 * or folds it, by a press on the title: nothing on a card is open until the
 * person opens it (DL-605 item 3), and nothing but the person changes it.
 *
 * One exception keeps what is typed in sight: where the opened header leaves
 * the box's pinned area too short to show the line being typed and Send
 * together, it folds while the box has focus, and opens again when the
 * writing is done: the keyboard goes, focus goes back to the card outside the
 * box, or what was written is sent.
 *
 * Folding never moves the line being read: the body is scrolled by what the
 * header gave up, as far as it can. No room is held above the text where it
 * cannot scroll that far, so no gap is ever left between the bar and the
 * card (DL-607 item 2). Folded or opened for writing, the thread stays where
 * the writer left it on screen while the card settles, so the round trip
 * puts everything back.
 */

import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { stuckHeldFoot } from "./Composer";

const BODY = '[data-testid="kanban-card-body"]';
const DOCK = "[data-card-dock]";
/** What only the opened header draws: focus reaching it opens the header. */
const HEAD_EXTRA = "[data-card-head-extra]";
/** A box being typed in: an answer's, a comment's, or a new card's. */
const ANSWER_BOX = "[data-composer] textarea";
/** The form around a box: its "To" row and Send are part of writing it. */
const COMPOSER = "[data-composer]";

/** About four lines of thread: the least the card must leave above its box. */
export const THREAD_MIN_PX = 96;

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
 * the box at its sticky stop. Its current position can rise as the area
 * scrolls, so that position must not force a fold. The caret is at the end of what is
 * being typed, on that last line. Nothing laid out, as while hidden, says
 * nothing.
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
    stuckHeldFoot(box, dock) -
    dock.getBoundingClientRect().top -
    dock.clientTop;
  return dock.clientHeight + 1 < foot - lineTop + held;
}

/** Scrolls this soon after the header moved are the body being put back. */
const SETTLE_MS = 150;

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

/** Why the header is folded: the reader's choice, or the typing's room. */
type Folded = "reader" | "typing";

export interface CardHeader {
  /** Folded to its one line; everything else in it is still read out. */
  hidden: boolean;
  /** A press on the folded title: opens it. */
  show: () => void;
  /** A press on the opened title: folds it. */
  hide: () => void;
  /**
   * What was written was sent. With no keyboard up the writing is done, so a
   * header folded for it comes back. With the phone's keyboard still up it
   * stays folded, as it would.
   */
  sent: () => void;
}

/**
 * @param panel the card's panel, once mounted
 * @param cardId the card shown; a new card starts with its header folded
 */
export function useCardHeader(
  panel: HTMLElement | null,
  cardId: string | null,
): CardHeader {
  const [folded, setFolded] = useState<Folded | null>("reader");
  const hidden = folded !== null;
  // Where the card's text was on screen before the header moved, so the line
  // under the reader's eye can be put back where it was.
  const textTopBefore = useRef<number | null>(null);
  const settleUntil = useRef(0);
  // Whether the header is folding or opening for writing.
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
    },
    [panel],
  );

  const flip = useCallback(
    (next: Folded | null) => {
      setFolded((was) => {
        // Already folded, it stays folded for the reason it first was.
        if (was !== null && next !== null) return was;
        if (was === next) return was;
        noteBefore(was, next);
        return next;
      });
    },
    [noteBefore],
  );
  /**
   * Folds for the writing where the line being typed and Send cannot both
   * show with the header open: what the person types must stay in sight.
   */
  const foldIfTypingHidden = useCallback(
    (panel: HTMLElement): void => {
      if (typedLineOutOfRoom(panel)) flip("typing");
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
    setFolded("reader");
    textTopBefore.current = null;
    forWriting.current = false;
  }, [cardId]);

  // The header folding hands its height to the body, which would slide the
  // text up by that much; the body is scrolled back by the same amount, so the
  // line being read stays where it is. Before paint, so nothing is seen to
  // jump. It runs when the header moved, so `hidden` is what it waits on.
  useLayoutEffect(() => {
    const was = textTopBefore.current;
    const writing = forWriting.current;
    textTopBefore.current = null;
    forWriting.current = false;
    keptTop.current = null;
    const body = panel?.querySelector<HTMLElement>(BODY);
    if (body == null || was === null) return;
    settleUntil.current = performance.now() + SETTLE_MS;
    // Where the body cannot scroll back that far, as far as it can: the text
    // then moves up rather than leave a gap above it (DL-607 item 2).
    body.scrollTop = Math.max(0, body.scrollTop + textTop(body) - was);
    // Only while folding for the writing: opened again, the card may then
    // scroll on purpose, to the line saying a reply was sent.
    if (writing && hidden) keptTop.current = body.scrollTop;
  }, [hidden, panel]);

  useEffect(() => {
    if (panel === null) return;
    const body = () => panel.querySelector<HTMLElement>(BODY);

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
      }
    };
    // The reader scrolling is theirs to keep.
    const onOwnScroll = () => {
      keptTop.current = null;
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
      // A box given focus where its typed line cannot be seen would take keys
      // typed out of sight.
      if (isAnswerBox(panel, el)) {
        foldIfTypingHidden(panel);
        return;
      }
      // Focus on what only the opened header draws opens it: nobody is left
      // focused on something they cannot see.
      if (el.closest(HEAD_EXTRA) !== null) {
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
    // over it, so the key is lost. Judged once the box has grown with the
    // key: a line that wraps or an Enter can take Send out of sight with no
    // other change.
    let typedFrame = 0;
    const onInput = (e: Event) => {
      if (!isAnswerBox(panel, e.target)) return;
      if (typedFrame !== 0) return;
      typedFrame = requestAnimationFrame(() => {
        typedFrame = 0;
        // Focus may have moved on in that frame, to a control in the header.
        if (!isAnswerBox(panel, document.activeElement)) return;
        foldIfTypingHidden(panel);
      });
    };

    // The keyboard is known a moment after the box takes focus, and can go
    // away with the box still focused. Folded only for typing, the header
    // opens again when the keyboard goes.
    const keyboard = new MutationObserver(() => {
      if (!keyboardUp()) doneWriting();
      else if (isAnswerBox(panel, document.activeElement))
        foldIfTypingHidden(panel);
    });
    keyboard.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-keyboard"],
    });

    // Scroll does not bubble, so it is caught on the way down. A press is
    // caught on the way down too, ahead of the control that moves focus.
    panel.addEventListener("scroll", onScroll, true);
    panel.addEventListener("wheel", onOwnScroll, { passive: true });
    panel.addEventListener("touchmove", onOwnScroll, { passive: true });
    panel.addEventListener("pointerdown", onPressStart, true);
    // A press can be let go anywhere on the page.
    document.addEventListener("pointerup", onPressEnd, true);
    document.addEventListener("pointercancel", onPressEnd, true);
    panel.addEventListener("focusin", onFocusIn);
    panel.addEventListener("input", onInput);
    return () => {
      if (typedFrame !== 0) cancelAnimationFrame(typedFrame);
      keyboard.disconnect();
      panel.removeEventListener("scroll", onScroll, true);
      panel.removeEventListener("wheel", onOwnScroll);
      panel.removeEventListener("touchmove", onOwnScroll);
      panel.removeEventListener("pointerdown", onPressStart, true);
      document.removeEventListener("pointerup", onPressEnd, true);
      document.removeEventListener("pointercancel", onPressEnd, true);
      panel.removeEventListener("focusin", onFocusIn);
      panel.removeEventListener("input", onInput);
    };
  }, [panel, flip, foldIfTypingHidden, doneWriting]);

  const show = useCallback(() => flip(null), [flip]);
  const hide = useCallback(() => flip("reader"), [flip]);
  const sent = useCallback(() => {
    if (!keyboardUp()) doneWriting();
  }, [doneWriting]);
  return { hidden, show, hide, sent };
}
