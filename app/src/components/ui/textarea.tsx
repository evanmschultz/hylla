import * as React from "react";

import { cn } from "@/lib/utils";

/**
 * The share of the screen a box may grow to before its text scrolls inside
 * it. Of what shows: with a phone's keyboard up that is the part above it, so
 * a long answer never takes the screen from what it answers.
 */
export const GROW_SHARE = 0.4;

/** What shows of the page, px tall: above the keyboard where one is up. */
function shownHeight(): number {
  return window.visualViewport?.height ?? window.innerHeight;
}

/**
 * The tallest a growing box may be: `GROW_SHARE` of what shows, and never
 * past `limit` where the caller has less room than that.
 */
export function growCap(limit: number | undefined, shown: number): number {
  const share = Math.floor(shown * GROW_SHARE);
  return limit === undefined ? share : Math.min(share, Math.floor(limit));
}

/**
 * A growing box's height: what its text needs, never under one line, never
 * over the cap. One line wins where the cap is smaller still.
 */
export function grownHeight(
  textPx: number,
  oneLinePx: number,
  cap: number,
): number {
  return Math.round(Math.max(oneLinePx, Math.min(textPx, cap)));
}

/**
 * The height `lines` lines need, from the heights of one and of two: in the
 * box's own font and padding, so it follows the text size setting.
 */
export function linesHeight(one: number, two: number, lines: number): number {
  return one + (lines - 1) * (two - one);
}

/**
 * The height one line needs, two lines need, and the box's text needs,
 * measured on a hidden copy beside it. Collapsing the box itself to measure it
 * shortens whatever scrolls around it for a moment, and WebKit then pulls that
 * scroll back to fit, moving what the reader is reading on every key.
 */
function measure(el: HTMLTextAreaElement): {
  one: number;
  two: number;
  text: number;
} {
  const copy = el.cloneNode(false) as HTMLTextAreaElement;
  copy.removeAttribute("id");
  copy.removeAttribute("name");
  copy.removeAttribute("data-testid");
  copy.removeAttribute("placeholder");
  copy.setAttribute("aria-hidden", "true");
  copy.tabIndex = -1;
  copy.rows = 1;
  Object.assign(copy.style, {
    position: "absolute",
    top: "0",
    left: "0",
    visibility: "hidden",
    pointerEvents: "none",
    height: "0px",
    minHeight: "0px",
    maxHeight: "none",
    overflowY: "hidden",
    width: `${el.offsetWidth}px`,
  });
  el.after(copy);
  try {
    // The border is added back because the box sizes its border too.
    const border = el.offsetHeight - el.clientHeight;
    copy.value = "";
    const one = copy.scrollHeight + border;
    copy.value = "\n";
    const two = copy.scrollHeight + border;
    copy.value = el.value;
    return { one, two, text: copy.scrollHeight + border };
  } finally {
    copy.remove();
  }
}

type TextareaProps = React.ComponentProps<"textarea"> & {
  /**
   * `false` gives the box a height of the caller's own (`style`, `rows`),
   * for a size the user chose. By default it is one line and grows.
   */
  autoGrow?: boolean;
  /** The room the caller has for it, px, where that is under the screen's share. */
  maxHeight?: number;
  /** The most lines it grows to, where that is under the screen's share. */
  maxLines?: number;
  /** Told the height the box took, so a control beside it can show it. */
  onHeightChange?: (px: number) => void;
};

/**
 * The app's multi-line text box. It starts as ONE line and grows with what is
 * typed, up to a share of the screen (`GROW_SHARE`), then scrolls inside; it
 * shrinks again as text is removed. A box that opens tall covers what the
 * user is answering before they have typed a word.
 */
function Textarea({
  className,
  autoGrow = true,
  maxHeight,
  maxLines,
  onHeightChange,
  ref,
  style,
  ...props
}: TextareaProps) {
  const box = React.useRef<HTMLTextAreaElement | null>(null);
  const attach = React.useCallback(
    (el: HTMLTextAreaElement | null) => {
      box.current = el;
      if (typeof ref === "function") ref(el);
      else if (ref != null) ref.current = el;
    },
    [ref],
  );
  const told = React.useRef(onHeightChange);
  told.current = onHeightChange;
  const toldPx = React.useRef<number | null>(null);
  const controlled = props.value !== undefined;

  const refit = React.useCallback(() => {
    const el = box.current;
    if (el === null) return;
    if (!autoGrow) {
      // A height of the caller's own scrolls whatever does not fit it.
      if (el.style.overflowY !== "") el.style.overflowY = "";
      return;
    }
    const { one, two, text } = measure(el);
    const room =
      maxLines === undefined
        ? maxHeight
        : Math.min(
            maxHeight ?? Number.POSITIVE_INFINITY,
            linesHeight(one, two, maxLines),
          );
    const px = grownHeight(text, one, growCap(room, shownHeight()));
    const next = `${px}px`;
    if (el.style.height !== next) el.style.height = next;
    // No bar on a box that shows all its text: a one-line box would draw one
    // for the sub-pixel its line box rounds over.
    const scrolls = text > px ? "auto" : "hidden";
    if (el.style.overflowY !== scrolls) el.style.overflowY = scrolls;
    if (px !== toldPx.current) {
      toldPx.current = px;
      told.current?.(px);
    }
  }, [autoGrow, maxHeight, maxLines]);

  // Every render: the text, the cap and the classes that size a line can each
  // have changed, and the height must be right before the paint.
  React.useLayoutEffect(refit);

  React.useEffect(() => {
    const el = box.current;
    if (el === null || !autoGrow) return;
    // Text re-wraps when the box changes width, and the cap follows the
    // keyboard and the window.
    let width = el.offsetWidth;
    let frame = 0;
    const observer =
      typeof ResizeObserver === "undefined"
        ? null
        : new ResizeObserver(() => {
            if (el.offsetWidth === width) return;
            width = el.offsetWidth;
            // Refitting changes this observed box's height. Leave delivery
            // before writing it so WebKit can finish the current resize batch.
            if (frame === 0)
              frame = requestAnimationFrame(() => {
                frame = 0;
                refit();
              });
          });
    observer?.observe(el);
    const vv = window.visualViewport;
    vv?.addEventListener("resize", refit);
    window.addEventListener("resize", refit);
    // A box nobody controls changes its text without a render. A controlled
    // one is fitted by its render, and must not be fitted here: telling the
    // caller its height renders it before React has read the key just typed,
    // which puts the box's old text back over that key.
    if (!controlled) el.addEventListener("input", refit);
    return () => {
      observer?.disconnect();
      cancelAnimationFrame(frame);
      vv?.removeEventListener("resize", refit);
      window.removeEventListener("resize", refit);
      el.removeEventListener("input", refit);
    };
  }, [autoGrow, refit, controlled]);

  return (
    <textarea
      data-slot="textarea"
      ref={attach}
      // One line until there is more: the browser's own default is two.
      rows={autoGrow ? 1 : undefined}
      className={cn(
        // `field-sizing-fixed`: the height is set here, the same way in every
        // engine, and a box that also sized itself would fight it.
        // A word longer than the box (a pasted link) wraps: WebKit otherwise
        // runs it off the side, where no growing shows it.
        "flex field-sizing-fixed w-full resize-none [overflow-wrap:anywhere] rounded-2xl border border-transparent bg-input/50 px-3 py-3 text-body transition-[color,box-shadow,background-color] outline-none placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/30 disabled:cursor-not-allowed disabled:opacity-50 aria-invalid:border-destructive aria-invalid:ring-3 aria-invalid:ring-destructive/20 dark:aria-invalid:border-destructive/50 dark:aria-invalid:ring-destructive/40",
        !autoGrow && "min-h-16",
        className,
      )}
      style={style}
      {...props}
    />
  );
}

export { Textarea };
