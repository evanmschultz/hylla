import { appliedZoom } from "@/lib/useZoom";

/**
 * iOS keeps the layout viewport full-height when the soft keyboard opens and
 * shrinks only the visual viewport, shifting it by `offsetTop`. The app shell
 * is pinned to the visual viewport so the key bar lands on the keyboard's top
 * edge instead of behind it.
 */
export type ViewportBox = { top: number; height: number; keyboard: boolean };

/**
 * A shrink smaller than this, in screen points, is browser chrome settling,
 * not a keyboard. A phone's landscape keyboard is about 160 points tall.
 */
const KEYBOARD_MIN = 120;

/**
 * `zoom` is the page's own: the keyboard keeps its size on the glass while a
 * zoomed page's px grow, so the same keyboard measures fewer of them.
 */
export function viewportBox(
  layoutHeight: number,
  visualHeight: number,
  visualOffsetTop: number,
  zoom = 1,
): ViewportBox {
  const height = Math.max(0, Math.round(visualHeight));
  return {
    top: Math.max(0, Math.round(visualOffsetTop)),
    height,
    keyboard: (layoutHeight - height) * zoom > KEYBOARD_MIN,
  };
}

let resting = { width: 0, height: 0 };

/**
 * The layout viewport's height with no keyboard up: the tallest it has been
 * at this width. WebKit does not always leave the layout viewport alone: with
 * some fields focused it shrinks it to the visual one, and a keyboard measured
 * against that is no keyboard at all. A new width is a turned or re-zoomed
 * page, whose heights start over.
 */
export function restingLayoutHeight(): number {
  const width = window.innerWidth;
  const height = window.innerHeight;
  if (resting.width !== width || height > resting.height) {
    resting = { width, height };
  }
  return resting.height;
}

/** How much of the screen's height the keyboard covers now, in CSS px. */
export function keyboardInset(): number {
  const vv = window.visualViewport;
  if (!vv) return 0;
  return Math.max(0, restingLayoutHeight() - vv.height - vv.offsetTop);
}

/**
 * True once `trackVisualViewport` owns the document root: the shell then ends
 * at the keyboard's top edge, so nothing inside it needs to float onto it.
 */
export function shellPinnedToVisualViewport(): boolean {
  return document.documentElement.dataset.keyboard !== undefined;
}

/**
 * WebKit scrolls the LAYOUT viewport to bring a focused field above the
 * keyboard, and does it even where the document has nothing to scroll. The
 * shell is fixed to the layout viewport, so that scroll drags the whole app —
 * header, terminal and key bar — out from under the visual viewport that
 * `--vv-top` pinned it to. Returning to zero is what keeps the two agreeing.
 */
function pinLayoutViewport(): () => void {
  const home = () => {
    if (window.scrollX !== 0 || window.scrollY !== 0) window.scrollTo(0, 0);
  };
  home();
  window.addEventListener("scroll", home, true);
  return () => window.removeEventListener("scroll", home, true);
}

/** Input types that raise no text keyboard, so nothing needs to clear it. */
const NOT_TYPED = new Set([
  "checkbox",
  "radio",
  "range",
  "color",
  "file",
  "button",
  "submit",
  "reset",
  "image",
  "hidden",
]);

/** Space kept between a revealed field and the keyboard's edge. */
const REVEAL_MARGIN = 12;

/**
 * Marks what a form says about its field from above it, kept in view with
 * the field while the keyboard is up (`revealField`).
 */
export const SHOWN_WITH_FIELD = "[data-shown-with-field]";

/** A stretch of the screen, top to bottom, in viewport px. */
type Span = { top: number; bottom: number };

/** Lines kept in view above the one being typed, so it is read in context. */
const CONTEXT_LINES = 1;

/**
 * A field the soft keyboard types into. The terminal's own input is not one:
 * the terminal keeps its prompt in view itself, and a second hand scrolling
 * its pane would fight it.
 */
export function isTypingField(el: Element | null): el is HTMLElement {
  if (!(el instanceof HTMLElement) || el.closest(".xterm") !== null) {
    return false;
  }
  if (el instanceof HTMLTextAreaElement) return true;
  if (el instanceof HTMLInputElement) return !NOT_TYPED.has(el.type);
  return el.isContentEditable === true;
}

/** What a hidden copy of a text box needs to wrap its text as the box does. */
const MIRRORED = [
  "boxSizing",
  "width",
  "paddingTop",
  "paddingRight",
  "paddingBottom",
  "paddingLeft",
  "borderTopWidth",
  "borderRightWidth",
  "borderBottomWidth",
  "borderLeftWidth",
  "borderTopStyle",
  "borderRightStyle",
  "borderBottomStyle",
  "borderLeftStyle",
  "fontFamily",
  "fontSize",
  "fontWeight",
  "fontStyle",
  "fontVariant",
  "fontStretch",
  "letterSpacing",
  "wordSpacing",
  "lineHeight",
  "textTransform",
  "textIndent",
  "tabSize",
  "wordBreak",
  "overflowWrap",
] as const;

/**
 * Where the caret's line sits in a text area, from its top edge: the text up
 * to the caret is laid out in a hidden copy that wraps as the box does. A
 * text area exposes no caret geometry of its own.
 */
function textAreaCaret(field: HTMLTextAreaElement): {
  top: number;
  height: number;
} {
  const style = getComputedStyle(field);
  const copy = document.createElement("div");
  for (const key of MIRRORED) copy.style[key] = style[key];
  Object.assign(copy.style, {
    position: "absolute",
    top: "0",
    left: "0",
    visibility: "hidden",
    pointerEvents: "none",
    overflow: "hidden",
    height: "auto",
    whiteSpace: "pre-wrap",
  });
  copy.setAttribute("aria-hidden", "true");
  const end = field.selectionEnd ?? field.value.length;
  copy.textContent = field.value.slice(0, end);
  const mark = document.createElement("span");
  // Zero width, so it sits on the caret's line and moves no wrap.
  mark.textContent = "​";
  copy.append(mark);
  document.body.append(copy);
  try {
    // The marker spans only the glyphs; the line is `line-height` tall, the
    // difference split above and below them.
    const glyphs = mark.offsetHeight;
    const lineHeight = Number.parseFloat(style.lineHeight);
    const height = lineHeight > glyphs ? lineHeight : glyphs;
    return {
      top:
        field.clientTop +
        mark.offsetTop -
        (height - glyphs) / 2 -
        field.scrollTop,
      height,
    };
  } finally {
    copy.remove();
  }
}

/**
 * The box of the line a collapsed selection sits on. A caret on an empty line
 * has no box of its own, so the line's element gives it.
 */
function caretLineBox(range: Range, field: HTMLElement): DOMRect | null {
  const own = range.getBoundingClientRect();
  if (own.height > 0) return own;
  const at = range.endContainer;
  let el: Element | null =
    at instanceof Element ? at : (at.parentElement ?? null);
  if (el === field) {
    const child = field.childNodes[range.endOffset] ?? field.lastChild;
    el = child instanceof Element ? child : null;
  }
  if (el === null || !field.contains(el)) return null;
  const box = el.getBoundingClientRect();
  return box.height > 0 ? box : null;
}

/**
 * The line being typed, with `context` lines above it, in viewport px. A
 * one-line input is its own line. Where no caret can be read, the field.
 */
export function caretSpan(
  field: HTMLElement,
  context = CONTEXT_LINES,
): { top: number; bottom: number } {
  const box = field.getBoundingClientRect();
  if (field instanceof HTMLTextAreaElement) {
    const caret = textAreaCaret(field);
    if (caret.height > 0) {
      const top = box.top + caret.top;
      // The first line has none above it; the padding above it is no line
      // to keep in view, and counting it can crowd Send off the space.
      const firstLine =
        box.top +
        field.clientTop +
        (Number.parseFloat(getComputedStyle(field).paddingTop) || 0) -
        field.scrollTop;
      return {
        top: Math.max(
          box.top,
          Math.min(firstLine, top),
          top - caret.height * context,
        ),
        bottom: Math.min(box.bottom, top + caret.height),
      };
    }
    return box;
  }
  if (field instanceof HTMLInputElement) return box;
  const selection = document.getSelection();
  if (selection === null || selection.rangeCount === 0) return box;
  const range = selection.getRangeAt(0);
  if (!field.contains(range.endContainer)) return box;
  const line = caretLineBox(range, field);
  if (line === null) return box;
  return {
    top: Math.max(box.top, line.top - line.height * context),
    bottom: line.bottom,
  };
}

/**
 * Scrolls every pane holding `field` just far enough that it sits inside
 * `band`, the part of the screen the keyboard leaves. Only panes that scroll
 * are moved: the shell is fixed, so the pinned layout viewport cannot carry
 * the field up the way WebKit's own focus scroll would.
 *
 * `whole` brings the field and its Send where both fit, else the line being
 * typed and Send, else the field alone. Otherwise only the line being typed
 * is kept in view, so typing moves nothing while that line and, with `send`,
 * the form's Send below it show. A box that grows as it fills pushes its Send
 * down a line at a time, and a Send under the keyboard cannot be pressed
 * until the keyboard is put away. Either way the caret's line is never left
 * under the keyboard.
 *
 * A text box whose text outgrew it scrolls inside itself, and its own scroll
 * can hide the caret's line where no pane holding it can reach: its text
 * re-wraps when the box changes width, and the scroll that showed the caret
 * no longer does. So the box's own text is scrolled first, to the caret's
 * line within the box, and again last, within what of the box shows.
 */
export function revealField(
  field: HTMLElement,
  band: { top: number; bottom: number },
  whole = true,
  send = whole,
): void {
  if (field.closest("[data-phone-send-warning]") !== null) return;
  // An open picker's choice takes the room its owner fitted for it. Revealing
  // the text box instead can push that choice past the pane's foot.
  const activeId = field.getAttribute("aria-activedescendant");
  const active = activeId ? document.getElementById(activeId) : null;
  const controls = (field.getAttribute("aria-controls") ?? "")
    .split(/\s+/)
    .some((id) => document.getElementById(id)?.contains(active) === true);
  const choice =
    active instanceof HTMLElement &&
    controls &&
    active.getAttribute("role") === "option" &&
    active.closest("[data-link-picker], [data-mention-picker]") !== null &&
    active.closest('[hidden], [aria-hidden="true"]') === null &&
    active.getBoundingClientRect().height > 0
      ? active
      : null;
  const box = field instanceof HTMLTextAreaElement ? field : null;
  if (box) keepCaretInBox(box, box.getBoundingClientRect());
  // A field in a form is typed to be sent: its Send comes up with it when
  // both fit, or the answer cannot be sent until the keyboard goes away.
  const form = send ? field.closest("form") : null;
  const submit = form?.querySelector<HTMLElement>('[type="submit"]') ?? null;
  // What the form says about the field above it, such as a file it refused,
  // comes up with it where all of it fits: said out of sight, it is not said.
  const said = form?.querySelector<HTMLElement>(SHOWN_WITH_FIELD) ?? null;
  // What the field's nearest pane holds over its top, as a board composer
  // pinned under a card holds its label line and "To" row: the field's own
  // scroll margin says how much, the way it does to the browser's scrolling.
  let held = Number.parseFloat(getComputedStyle(field).scrollMarginTop) || 0;
  for (let pane = field.parentElement; pane; pane = pane.parentElement) {
    const { overflowY } = getComputedStyle(pane);
    if (overflowY !== "auto" && overflowY !== "scroll") continue;
    const covers = held;
    held = 0;
    if (pane.scrollHeight <= pane.clientHeight) continue;
    const shown = pane.getBoundingClientRect();
    // Held, a sticky line stops inside the pane's border and top padding.
    const heldFoot =
      covers > 0
        ? shown.top +
          pane.clientTop +
          (Number.parseFloat(getComputedStyle(pane).paddingTop) || 0) +
          covers
        : shown.top;
    const edge = {
      top: Math.max(heldFoot, band.top),
      bottom: Math.min(shown.bottom, band.bottom),
    };
    if (choice !== null && pane.contains(choice)) {
      scrollInto(
        pane,
        choice,
        choice.getBoundingClientRect(),
        edge.top,
        edge.bottom,
      );
      continue;
    }
    // A pane that holds lines over its top fits what it holds under them to
    // its own edges (`fitPinned`): its owner keeps Send at its foot. Kept
    // clear of those edges by a margin too, every key typed moved it by the
    // margin, carrying a send's refusal up under the held lines.
    const spaced =
      covers > 0
        ? edge
        : {
            top: edge.top + REVEAL_MARGIN,
            bottom: edge.bottom - REVEAL_MARGIN,
          };
    const fieldBox = field.getBoundingClientRect();
    const caret = caretSpan(field);
    // Where even one line of context does not fit, the line being typed
    // alone: a caret under the keyboard is typing blind.
    const bare = caretSpan(field, 0);
    const sendBottom = submit?.getBoundingClientRect().bottom;
    const toSend = (from: Span): Span =>
      sendBottom === undefined
        ? from
        : { top: from.top, bottom: Math.max(from.bottom, sendBottom) };
    const saidBox =
      said === null || said.childElementCount === 0
        ? null
        : said.getBoundingClientRect();
    const withSaid = (from: Span): Span | null =>
      saidBox === null || saidBox.height === 0
        ? null
        : { top: Math.min(from.top, saidBox.top), bottom: from.bottom };
    // The most that fits, Send before the rest of the field: the answer can
    // be sent, and the line being typed shows, whatever else is scrolled off.
    // A zoomed phone leaves so little that the line and Send may fit only
    // edge to edge, and that still beats leaving Send under the keyboard.
    // What the form says above the field leads, where it fits too.
    const first = withSaid(toSend(whole ? fieldBox : caret));
    const tries: [Span, Span][] = [
      ...(first === null ? [] : ([[first, spaced]] as [Span, Span][])),
      ...((whole
        ? [
            [toSend(fieldBox), spaced],
            [toSend(caret), spaced],
            [toSend(caret), edge],
            [fieldBox, spaced],
            [caret, spaced],
          ]
        : [
            [toSend(caret), spaced],
            [toSend(caret), edge],
            [caret, spaced],
          ]) as [Span, Span][]),
    ];
    const [target, within] = tries.find(
      ([t, room]) => t.bottom - t.top <= room.bottom - room.top,
    ) ?? [bare, edge];
    scrollInto(pane, field, target, within.top, within.bottom);
  }
  if (box) keepCaretInBox(box, shownOf(box, band));
}

/**
 * What of `field` can be seen, in viewport px: inside `band`, less the reveal
 * margin, and inside every box that clips what it holds.
 */
function shownOf(
  field: HTMLElement,
  band: { top: number; bottom: number },
): { top: number; bottom: number } {
  let top = band.top + REVEAL_MARGIN;
  let bottom = band.bottom - REVEAL_MARGIN;
  for (let el = field.parentElement; el; el = el.parentElement) {
    if (getComputedStyle(el).overflowY === "visible") continue;
    const at = el.getBoundingClientRect();
    top = Math.max(top, at.top);
    bottom = Math.min(bottom, at.bottom);
  }
  return { top, bottom };
}

/**
 * Scrolls a text box's own text so the caret's line, with `CONTEXT_LINES`
 * above it, lies within the box's visible text and within `shown`. Where both
 * do not fit, the caret's line wins. A line already there moves nothing.
 */
function keepCaretInBox(
  field: HTMLTextAreaElement,
  shown: { top: number; bottom: number },
): void {
  if (field.scrollHeight <= field.clientHeight) return;
  const caret = textAreaCaret(field);
  if (caret.height <= 0) return;
  const at = field.getBoundingClientRect();
  // Inside the box's padding, where its text rests when scrolled to an end.
  const style = getComputedStyle(field);
  const inner = at.top + field.clientTop;
  const top = Math.max(
    inner + (Number.parseFloat(style.paddingTop) || 0),
    shown.top,
  );
  const bottom = Math.min(
    inner + field.clientHeight - (Number.parseFloat(style.paddingBottom) || 0),
    shown.bottom,
  );
  // Nothing of the box shows: its own scroll cannot bring anything into view.
  if (bottom <= top) return;
  const line = at.top + caret.top;
  const lineBottom = line + caret.height;
  const context = line - caret.height * CONTEXT_LINES;
  let by = 0;
  if (lineBottom > bottom) {
    by = lineBottom - bottom;
  } else if (context < top) {
    by = Math.max(context - top, lineBottom - bottom);
  }
  // Whole pixels, rounded away from the edge: a fraction left over would
  // leave the line's edge clipped.
  by = by > 0 ? Math.ceil(by) : Math.floor(by);
  if (by !== 0) field.scrollTop = field.scrollTop + by;
}

/**
 * Moves `pane` so `target` lies within `top`..`bottom`, and puts it back when
 * the field did not move with it: a field pinned by `position: sticky` stays
 * where it is, and scrolling under it only moves what the reader is reading.
 */
function scrollInto(
  pane: HTMLElement,
  field: HTMLElement,
  target: { top: number; bottom: number },
  top: number,
  bottom: number,
): void {
  let by = 0;
  if (target.bottom > bottom) {
    // Too tall to fit: its top stays in view, where the reading starts.
    by = Math.max(0, Math.min(target.bottom - bottom, target.top - top));
  } else if (target.top < top) {
    by = target.top - top;
  }
  // Whole pixels, rounded away from the edge: WebKit keeps a scroll offset as
  // a whole number, so a move under one pixel would be dropped and the
  // target's edge left past it.
  by = by > 0 ? Math.ceil(by) : Math.floor(by);
  if (by === 0) return;
  const was = pane.scrollTop;
  const before = field.getBoundingClientRect().top;
  pane.scrollTop = was + by;
  if (Math.abs(field.getBoundingClientRect().top - before) < 1) {
    pane.scrollTop = was;
  }
}

/**
 * The height of the bar Hylla draws on top of the keyboard. To everything
 * else on screen it is part of the keyboard: the shell, panels and dialogs end
 * above it, and a field is brought up above it, so nothing is typed under it.
 */
let keyboardBar = 0;
/** Re-measures at once; set while `trackVisualViewport` runs. */
let remeasure: (() => void) | null = null;

/**
 * Sets the keyboard bar's height, in CSS px, and lays the shell out around it
 * before the next paint: a frame late, the bar would be drawn over the bottom
 * of the screen it has not yet made room in.
 */
export function setKeyboardBarHeight(px: number): void {
  const next = Math.max(0, Math.round(px));
  if (next === keyboardBar) return;
  keyboardBar = next;
  document.documentElement.style.setProperty(
    "--keyboard-bar-height",
    `${next}px`,
  );
  remeasure?.();
}

/**
 * Pins `root` to the visual viewport via CSS vars; returns the unsubscribe.
 * iOS fires resize and scroll together for one keyboard animation, so the
 * write is coalesced to one per frame and skipped when the box is unchanged:
 * two writes for one movement race each other through every observer below.
 *
 * With the keyboard up, the focused field is brought above it, on the frame
 * after the shell has shrunk and again whenever focus moves to another field.
 * Each keystroke and caret move then keeps the line being typed above it, and
 * the form's Send with it where both fit: a box that grows as it fills, or a
 * caret moved down a long answer, would otherwise carry the text, or the one
 * button that sends it, under the keyboard.
 *
 * The caret's line is kept in view with the keyboard down too, and after the
 * phone turns: a turn re-wraps a text box's text without moving its own
 * scroll, and can leave the visual viewport's box as it was.
 */
export function trackVisualViewport(root: HTMLElement): () => void {
  const unpin = pinLayoutViewport();
  const vv = window.visualViewport;
  if (!vv) return unpin;
  let frame = 0;
  let revealFrame = 0;
  let whole = false;
  let last = "";
  const reveal = () => {
    revealFrame = 0;
    // With no keyboard to clear, only the line being typed is kept in view.
    const up = root.dataset.keyboard === "open";
    const all = whole && up;
    whole = false;
    const field = document.activeElement;
    if (!isTypingField(field)) return;
    revealField(
      field,
      { top: vv.offsetTop, bottom: vv.offsetTop + vv.height - keyboardBar },
      all,
      up,
    );
  };
  // A frame later, so the shell's new height, or the box's new text, has
  // been laid out first.
  const scheduleReveal = () => {
    whole = true;
    if (revealFrame === 0) revealFrame = requestAnimationFrame(reveal);
  };
  const scheduleCaret = () => {
    if (revealFrame === 0) revealFrame = requestAnimationFrame(reveal);
  };
  let mounted = false;
  const write = () => {
    frame = 0;
    // One height for both: WebKit can report the layout viewport as short as
    // the visual one while a keyboard is up, which would read as no keyboard
    // and put overlays under it.
    const layout = restingLayoutHeight();
    const box = viewportBox(layout, vv.height, vv.offsetTop, appliedZoom());
    const next = `${box.top}/${box.height}/${box.keyboard}/${keyboardBar}`;
    if (next === last) return;
    last = next;
    const height = Math.max(0, box.height - keyboardBar);
    // Overlays portal outside the shell, so they are told where the keyboard
    // starts rather than inheriting the shell's box.
    const bottom = Math.max(0, layout - box.top - height);
    root.style.setProperty("--vv-top", `${box.top}px`);
    root.style.setProperty("--vv-height", `${height}px`);
    root.style.setProperty("--vv-bottom", `${Math.round(bottom)}px`);
    root.dataset.keyboard = box.keyboard ? "open" : "closed";
    if (box.keyboard) scheduleReveal();
    // The first box is the page's own, before anything could have moved.
    else if (mounted) scheduleCaret();
  };
  const schedule = () => {
    if (frame === 0) frame = requestAnimationFrame(write);
  };
  const onTurn = () => {
    schedule();
    scheduleCaret();
  };
  // What holds the field can move it after it was brought up: the board's
  // answer box stops being pinned once the keyboard shortens its panel, and
  // drops back into the page below what shows. A layout change on the field
  // or anything holding it is followed as a new focus is.
  const holders =
    typeof MutationObserver === "undefined"
      ? null
      : new MutationObserver(scheduleReveal);
  const onFocusIn = () => {
    holders?.disconnect();
    const field = document.activeElement;
    if (isTypingField(field)) {
      for (
        let el: HTMLElement | null = field;
        el !== null && el !== root && el !== document.body;
        el = el.parentElement
      ) {
        holders?.observe(el, {
          attributes: true,
          attributeFilter: ["class", "style"],
        });
      }
    }
    scheduleReveal();
  };
  const onFocusOut = () => holders?.disconnect();
  write();
  mounted = true;
  remeasure = () => {
    if (frame !== 0) cancelAnimationFrame(frame);
    write();
  };
  vv.addEventListener("resize", schedule);
  vv.addEventListener("scroll", schedule);
  window.addEventListener("resize", onTurn);
  window.addEventListener("orientationchange", onTurn);
  document.addEventListener("focusin", onFocusIn, true);
  document.addEventListener("focusout", onFocusOut, true);
  document.addEventListener("input", scheduleCaret, true);
  document.addEventListener("selectionchange", scheduleCaret);
  return () => {
    remeasure = null;
    if (frame !== 0) cancelAnimationFrame(frame);
    if (revealFrame !== 0) cancelAnimationFrame(revealFrame);
    holders?.disconnect();
    unpin();
    vv.removeEventListener("resize", schedule);
    vv.removeEventListener("scroll", schedule);
    window.removeEventListener("resize", onTurn);
    window.removeEventListener("orientationchange", onTurn);
    document.removeEventListener("focusin", onFocusIn, true);
    document.removeEventListener("focusout", onFocusOut, true);
    document.removeEventListener("input", scheduleCaret, true);
    document.removeEventListener("selectionchange", scheduleCaret);
  };
}
