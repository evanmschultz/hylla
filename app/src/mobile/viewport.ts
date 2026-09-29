/**
 * iOS keeps the layout viewport full-height when the soft keyboard opens and
 * shrinks only the visual viewport, shifting it by `offsetTop`. The app shell
 * is pinned to the visual viewport so the key bar lands on the keyboard's top
 * edge instead of behind it.
 */
export type ViewportBox = { top: number; height: number; keyboard: boolean };

/** A shrink smaller than this is browser chrome settling, not a keyboard. */
const KEYBOARD_MIN = 120;

export function viewportBox(
  layoutHeight: number,
  visualHeight: number,
  visualOffsetTop: number,
): ViewportBox {
  const height = Math.max(0, Math.round(visualHeight));
  return {
    top: Math.max(0, Math.round(visualOffsetTop)),
    height,
    keyboard: layoutHeight - height > KEYBOARD_MIN,
  };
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
 * A field the soft keyboard types into. The terminal's own input is not one:
 * the terminal keeps its prompt in view itself, and a second hand scrolling
 * its pane would fight it.
 */
function isTypingField(el: Element | null): el is HTMLElement {
  if (!(el instanceof HTMLElement) || el.closest(".xterm") !== null) {
    return false;
  }
  if (el instanceof HTMLTextAreaElement) return true;
  if (el instanceof HTMLInputElement) return !NOT_TYPED.has(el.type);
  return el.isContentEditable === true;
}

/**
 * Scrolls every pane holding `field` just far enough that it sits inside
 * `band`, the part of the screen the keyboard leaves. Only panes that scroll
 * are moved: the shell is fixed, so the pinned layout viewport cannot carry
 * the field up the way WebKit's own focus scroll would.
 */
export function revealField(
  field: HTMLElement,
  band: { top: number; bottom: number },
): void {
  // A field in a form is typed to be sent: its Send comes up with it when
  // both fit, or the answer cannot be sent until the keyboard goes away.
  const send = field
    .closest("form")
    ?.querySelector<HTMLElement>('[type="submit"]');
  for (let pane = field.parentElement; pane; pane = pane.parentElement) {
    const { overflowY } = getComputedStyle(pane);
    if (overflowY !== "auto" && overflowY !== "scroll") continue;
    if (pane.scrollHeight <= pane.clientHeight) continue;
    const shown = pane.getBoundingClientRect();
    const top = Math.max(shown.top, band.top) + REVEAL_MARGIN;
    const bottom = Math.min(shown.bottom, band.bottom) - REVEAL_MARGIN;
    const box = field.getBoundingClientRect();
    // A field taller than the space keeps the line being typed on in view:
    // its top would leave that line under the keyboard as the text grows.
    const at =
      box.bottom - box.top > bottom - top
        ? (caretLine(field, box) ?? box)
        : withSend(box, send, bottom - top);
    if (at.bottom > bottom) {
      pane.scrollTop += Math.max(0, Math.min(at.bottom - bottom, at.top - top));
    } else if (at.top < top) {
      pane.scrollTop -= top - at.top;
    }
  }
}

/**
 * Where the caret's line is on screen in a text box, measured on a hidden
 * copy holding the text up to the caret. `null` for any other field, or one
 * whose caret cannot be read.
 */
function caretLine(
  field: HTMLElement,
  box: DOMRect,
): { top: number; bottom: number } | null {
  if (!(field instanceof HTMLTextAreaElement)) return null;
  const end = field.selectionEnd;
  if (typeof end !== "number") return null;
  const style = getComputedStyle(field);
  const line = Number.parseFloat(style.lineHeight);
  const lineHeight = Number.isFinite(line)
    ? line
    : Number.parseFloat(style.fontSize) * 1.2;
  if (!Number.isFinite(lineHeight) || lineHeight <= 0) return null;
  const copy = field.cloneNode(false) as HTMLTextAreaElement;
  copy.removeAttribute("id");
  copy.setAttribute("aria-hidden", "true");
  copy.tabIndex = -1;
  copy.value = field.value.slice(0, end);
  Object.assign(copy.style, {
    position: "absolute",
    top: "0",
    left: "0",
    visibility: "hidden",
    pointerEvents: "none",
    height: "0px",
    width: `${field.offsetWidth}px`,
  });
  field.after(copy);
  let upTo: number;
  try {
    upTo = copy.scrollHeight - Number.parseFloat(style.paddingBottom || "0");
  } finally {
    copy.remove();
  }
  const borderTop = Number.parseFloat(style.borderTopWidth || "0") || 0;
  const bottom = Math.min(
    box.bottom,
    Math.max(
      box.top + lineHeight,
      box.top + borderTop + upTo - field.scrollTop,
    ),
  );
  return { top: bottom - lineHeight, bottom };
}

/** Set while a tracker runs: brings the focused field above the keyboard. */
let revealRequest: (() => void) | null = null;

/**
 * Brings the focused field above the keyboard again on the next frame. For a
 * field that moved while focus stayed on it — a box that stops being pinned
 * once the keyboard shortens its panel — which no focus or keyboard event
 * reports. Does nothing with the keyboard down or no tracker running.
 */
export function requestReveal(): void {
  revealRequest?.();
}

/**
 * The span from `field` down to its form's Send, where that fits in `room`;
 * otherwise the field alone, since typing is what the keyboard is up for.
 */
function withSend(
  field: DOMRect,
  send: HTMLElement | null | undefined,
  room: number,
): { top: number; bottom: number } {
  if (!send) return field;
  const at = send.getBoundingClientRect();
  if (at.bottom <= field.bottom) return field;
  return at.bottom - field.top <= room
    ? { top: field.top, bottom: at.bottom }
    : field;
}

/**
 * Pins `root` to the visual viewport via CSS vars; returns the unsubscribe.
 * iOS fires resize and scroll together for one keyboard animation, so the
 * write is coalesced to one per frame and skipped when the box is unchanged:
 * two writes for one movement race each other through every observer below.
 *
 * With the keyboard up, the focused field is brought above it, on the frame
 * after the shell has shrunk, again whenever focus moves to another field,
 * and again on every edit, so text that grows the field or wraps to a new
 * line never goes under the keyboard while it is typed.
 */
export function trackVisualViewport(root: HTMLElement): () => void {
  const unpin = pinLayoutViewport();
  const vv = window.visualViewport;
  if (!vv) return unpin;
  let frame = 0;
  let revealFrame = 0;
  let last = "";
  const reveal = () => {
    revealFrame = 0;
    if (root.dataset.keyboard !== "open") return;
    const field = document.activeElement;
    if (!isTypingField(field)) return;
    revealField(field, { top: vv.offsetTop, bottom: vv.offsetTop + vv.height });
  };
  // A frame later, so the shell's new height has been laid out first.
  const scheduleReveal = () => {
    if (revealFrame === 0) revealFrame = requestAnimationFrame(reveal);
  };
  const write = () => {
    frame = 0;
    const box = viewportBox(window.innerHeight, vv.height, vv.offsetTop);
    const next = `${box.top}/${box.height}/${box.keyboard}`;
    if (next === last) return;
    last = next;
    // Overlays portal outside the shell, so they are told where the keyboard
    // starts rather than inheriting the shell's box.
    const bottom = Math.max(0, window.innerHeight - box.top - box.height);
    root.style.setProperty("--vv-top", `${box.top}px`);
    root.style.setProperty("--vv-height", `${box.height}px`);
    root.style.setProperty("--vv-bottom", `${Math.round(bottom)}px`);
    root.dataset.keyboard = box.keyboard ? "open" : "closed";
    if (box.keyboard) scheduleReveal();
  };
  const schedule = () => {
    if (frame === 0) frame = requestAnimationFrame(write);
  };
  write();
  vv.addEventListener("resize", schedule);
  vv.addEventListener("scroll", schedule);
  document.addEventListener("focusin", scheduleReveal, true);
  document.addEventListener("input", scheduleReveal, true);
  revealRequest = scheduleReveal;
  return () => {
    if (frame !== 0) cancelAnimationFrame(frame);
    if (revealFrame !== 0) cancelAnimationFrame(revealFrame);
    unpin();
    vv.removeEventListener("resize", schedule);
    vv.removeEventListener("scroll", schedule);
    document.removeEventListener("focusin", scheduleReveal, true);
    document.removeEventListener("input", scheduleReveal, true);
    if (revealRequest === scheduleReveal) revealRequest = null;
  };
}
