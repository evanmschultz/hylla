/**
 * Whether a card panel's header is out of the way.
 *
 * The header is fixed above the card's scrolling body, so on a phone with the
 * keyboard up it takes the room the question needs, and the reader types an
 * answer to a question they can no longer see. It leaves when an answer is
 * being typed with the keyboard up, or when the reader has scrolled down past
 * it, and comes back the usual ways: scrolling up, pulling down at the top, a
 * tap on the card's text, the keyboard going away, or focus reaching one of
 * its controls, which is how a keyboard or a screen reader gets to them.
 *
 * While an answer is typed above the keyboard, scrolling does not bring it
 * back: the reader is going back over the question. The one-line bar the
 * panel shows in its place does (`show`).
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

const BODY = '[data-testid="kanban-card-body"]';
const HEADER = '[data-slot="sheet-header"]';
const ANSWER_BOX = '[data-testid="kanban-answer-form"] textarea';
/** A tap on one of these does its own job; it is not a tap on the text. */
const CONTROLS =
  'button, a, summary, input, textarea, select, label, [role="separator"], [role="button"], [contenteditable]';

/** Less than this is a finger settling, not a change of direction. */
const TURN_PX = 4;
/** A drag this far down at the top of the card asks for the header. */
const PULL_PX = 24;
/** How long after a touch, wheel or key a scroll still counts as the reader's:
 * a flicked scroll keeps moving after the finger lifts. */
const OWN_SCROLL_MS = 1000;
/** On a scrollbar, scrolls this soon after the header moved are the same
 * movement settling. */
const SETTLE_MS = 150;
/** Scroll frames closer together than this are one movement still going. */
const FRAME_GAP_MS = 60;

/** The way the reader is pushing the card; a scrollbar can go either way. */
type Way = "up" | "down" | "either";

const SCROLL_KEYS = new Map<string, Way>([
  ["PageUp", "up"],
  ["Home", "up"],
  ["ArrowUp", "up"],
  ["PageDown", "down"],
  ["End", "down"],
  ["ArrowDown", "down"],
  // Shift turns it round, so the key alone does not say.
  [" ", "either"],
]);

/** Where the body's first line sits on screen: its box and its padding both
 * change when the header moves. */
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

export interface CardHeader {
  /** The header takes no room and is not drawn; it is still read out. */
  hidden: boolean;
  /** Brings the header back, for the control shown in its place. */
  show: () => void;
}

/**
 * @param panel the card's panel, once mounted
 * @param cardId the card shown; a new card starts with its header in place
 */
export function useCardHeader(
  panel: HTMLElement | null,
  cardId: string | null,
): CardHeader {
  const [hidden, setHidden] = useState(false);
  // Where the card's text was on screen before the header moved, so the line
  // under the reader's eye can be put back where it was.
  const textTopBefore = useRef<number | null>(null);
  const lastScrollTop = useRef(0);
  const settleUntil = useRef(0);

  const flip = useCallback(
    (next: boolean) => {
      setHidden((was) => {
        if (was === next) return was;
        const body = panel?.querySelector<HTMLElement>(BODY);
        textTopBefore.current = body == null ? null : textTop(body);
        return next;
      });
    },
    [panel],
  );

  // biome-ignore lint/correctness/useExhaustiveDependencies: a new card resets it.
  useEffect(() => {
    setHidden(false);
    textTopBefore.current = null;
  }, [cardId]);

  // The header leaving hands its height to the body, which would slide the
  // text up by that much; the body is scrolled back by the same amount, so the
  // line being read stays where it is. Before paint, so nothing is seen to jump.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs when the header moved.
  useLayoutEffect(() => {
    const was = textTopBefore.current;
    textTopBefore.current = null;
    const body = panel?.querySelector<HTMLElement>(BODY);
    if (body == null) return;
    if (was !== null) {
      const moved = textTop(body) - was;
      if (moved !== 0) body.scrollTop = body.scrollTop + moved;
      settleUntil.current = performance.now() + SETTLE_MS;
    }
    lastScrollTop.current = body.scrollTop;
  }, [hidden, panel]);

  useEffect(() => {
    if (panel === null) return;
    let ownScrollUntil = 0;
    let ownWay: Way | null = null;
    let touchStartY: number | null = null;
    let touchLastY: number | null = null;
    const own = (way: Way) => {
      ownWay = way;
      ownScrollUntil = performance.now() + OWN_SCROLL_MS;
    };
    const body = () => panel.querySelector<HTMLElement>(BODY);
    // An answer is being typed above the keyboard. The little room left is
    // the question's: scrolling back up it is re-reading, and a header that
    // came back then would take most of the lines being re-read.
    const answering = () =>
      keyboardUp() && isAnswerBox(panel, document.activeElement);

    const onScroll = (e: Event) => {
      const el = body();
      if (el === null || e.target !== el) return;
      // Inside what can be scrolled: a rubber-band past either end reports
      // positions the content never rests at, and reads as a turn.
      const top = Math.min(
        Math.max(0, el.scrollTop),
        Math.max(0, el.scrollHeight - el.clientHeight),
      );
      const by = top - lastScrollTop.current;
      const now = performance.now();
      if (ownWay === "either" && now < settleUntil.current) {
        // A scrollbar does not say which way it is going, so the correction
        // above cannot be told from the reader turning back. Scrolls are let
        // go by while frames keep arriving, until the movement rests.
        settleUntil.current = Math.max(settleUntil.current, now + FRAME_GAP_MS);
        lastScrollTop.current = top;
        return;
      }
      if (now > ownScrollUntil) {
        lastScrollTop.current = top;
        return;
      }
      if (Math.abs(by) < TURN_PX) return;
      lastScrollTop.current = top;
      // The way the body moved has to be the way the reader pushed it. Putting
      // the text back after the header moves is a scroll too, and can land
      // while their own scroll is still running; it never agrees with them.
      if (by < 0) {
        if (ownWay !== "down" && !answering()) flip(false);
        return;
      }
      if (ownWay === "up") return;
      // Only once the header's own height has been scrolled past: the body can
      // then be scrolled back by that much, and can still be scrolled up.
      const header = panel.querySelector(HEADER);
      const headerPx = header?.getBoundingClientRect().height ?? 0;
      if (top > headerPx) flip(true);
    };

    // At the top there is nothing to scroll up through, so a pull down is the
    // same request.
    const onWheel = (e: WheelEvent) => {
      if (e.deltaY === 0) return;
      own(e.deltaY > 0 ? "down" : "up");
      if (e.deltaY < 0 && (body()?.scrollTop ?? 0) <= 0 && !answering())
        flip(false);
    };
    const onTouchStart = (e: TouchEvent) => {
      touchStartY = e.touches[0]?.clientY ?? null;
      touchLastY = touchStartY;
    };
    const onTouchMove = (e: TouchEvent) => {
      const y = e.touches[0]?.clientY;
      if (touchStartY === null || touchLastY === null || y === undefined)
        return;
      // A finger moving up the screen reads on down the card.
      if (y !== touchLastY) own(y < touchLastY ? "down" : "up");
      touchLastY = y;
      if (
        y - touchStartY > PULL_PX &&
        (body()?.scrollTop ?? 0) <= 0 &&
        !answering()
      )
        flip(false);
    };
    const onTouchEnd = () => {
      // A flick keeps moving the way it was going.
      if (ownWay !== null) own(ownWay);
      touchStartY = null;
      touchLastY = null;
    };
    const onPointer = (e: PointerEvent) => {
      // A press on the body itself is a press on its scrollbar, which says
      // nothing of the way until it moves.
      if (e.target === body()) own("either");
    };
    const onKeyDown = (e: KeyboardEvent) => {
      // On a control these keys are its own: End in a text box moves the
      // caret, and on a resize grip it resizes. Neither scrolls the card.
      const onControl =
        e.target instanceof Element && e.target.closest(CONTROLS) !== null;
      const way = SCROLL_KEYS.get(e.key);
      if (!onControl && way !== undefined) own(way);
    };

    const onFocusIn = (e: FocusEvent) => {
      const el = e.target;
      if (!(el instanceof HTMLElement)) return;
      if (isAnswerBox(panel, el)) {
        if (keyboardUp()) flip(true);
        return;
      }
      // Focus on the header's own controls, or on Close beside it, brings it
      // back: nobody is left focused on something they cannot see.
      if (
        el.closest(HEADER) !== null ||
        (el.parentElement === panel && el.matches("[data-sheet-close]"))
      )
        flip(false);
    };
    // On the next frame, never inside the event: React has not yet read the
    // key just typed, and a render made here puts the box's old text back
    // over it, so the key is lost.
    let typedFrame = 0;
    const onInput = (e: Event) => {
      if (!isAnswerBox(panel, e.target) || !keyboardUp()) return;
      if (typedFrame !== 0) return;
      typedFrame = requestAnimationFrame(() => {
        typedFrame = 0;
        // Focus may have moved on in that frame, to a control in the header.
        if (keyboardUp() && isAnswerBox(panel, document.activeElement))
          flip(true);
      });
    };
    const onClick = (e: MouseEvent) => {
      const el = e.target;
      if (!(el instanceof Element) || el.closest(BODY) === null) return;
      if (el.closest(CONTROLS) !== null) return;
      // The end of a drag that selected text is not a tap.
      if ((window.getSelection()?.toString() ?? "") !== "") return;
      flip(false);
    };

    // The keyboard is known a moment after the box takes focus, and can go
    // away with the box still focused.
    const keyboard = new MutationObserver(() => {
      if (!keyboardUp()) flip(false);
      else if (isAnswerBox(panel, document.activeElement)) flip(true);
    });
    keyboard.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-keyboard"],
    });
    // The box takes focus as the card opens, before anything here listens.
    if (keyboardUp() && isAnswerBox(panel, document.activeElement)) flip(true);

    // Scroll does not bubble, so it is caught on the way down.
    panel.addEventListener("scroll", onScroll, true);
    panel.addEventListener("wheel", onWheel, { passive: true });
    panel.addEventListener("touchstart", onTouchStart, { passive: true });
    panel.addEventListener("touchmove", onTouchMove, { passive: true });
    panel.addEventListener("touchend", onTouchEnd, { passive: true });
    panel.addEventListener("touchcancel", onTouchEnd, { passive: true });
    panel.addEventListener("pointerdown", onPointer);
    panel.addEventListener("pointerup", onPointer);
    panel.addEventListener("keydown", onKeyDown);
    panel.addEventListener("focusin", onFocusIn);
    panel.addEventListener("input", onInput);
    panel.addEventListener("click", onClick);
    return () => {
      if (typedFrame !== 0) cancelAnimationFrame(typedFrame);
      keyboard.disconnect();
      panel.removeEventListener("scroll", onScroll, true);
      panel.removeEventListener("wheel", onWheel);
      panel.removeEventListener("touchstart", onTouchStart);
      panel.removeEventListener("touchmove", onTouchMove);
      panel.removeEventListener("touchend", onTouchEnd);
      panel.removeEventListener("touchcancel", onTouchEnd);
      panel.removeEventListener("pointerdown", onPointer);
      panel.removeEventListener("pointerup", onPointer);
      panel.removeEventListener("keydown", onKeyDown);
      panel.removeEventListener("focusin", onFocusIn);
      panel.removeEventListener("input", onInput);
      panel.removeEventListener("click", onClick);
    };
  }, [panel, flip]);

  const show = useCallback(() => flip(false), [flip]);
  return { hidden, show };
}
