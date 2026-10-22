/**
 * The highlight under a picked "@" name, and the underline under a picked
 * `[[` link's words, in the composer's box (DL-681 item 1, Rule Zero). A text
 * box draws no highlight of its own, so a copy of its text lies
 * under it, laid out in the box's own font, padding and width, where only
 * each name's background shows. The box above it keeps every key, the caret
 * and what a screen reader hears; the copy is hidden from assistive tech.
 */

import {
  type ReactElement,
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
} from "react";
import type { MentionView } from "./mentionView";

/** The box's styles that decide where its text wraps. */
const LAYOUT = [
  "fontFamily",
  "fontSize",
  "fontWeight",
  "fontStyle",
  "fontStretch",
  "fontVariant",
  "lineHeight",
  "letterSpacing",
  "wordSpacing",
  "textIndent",
  "textTransform",
  "tabSize",
  "paddingTop",
  "paddingBottom",
  "paddingLeft",
  "borderTopWidth",
  "borderRightWidth",
  "borderBottomWidth",
  "borderLeftWidth",
  "boxSizing",
] as const;

export function MentionMirror({
  box,
  view,
}: {
  box: RefObject<HTMLTextAreaElement | null>;
  view: MentionView;
}): ReactElement {
  const mirror = useRef<HTMLDivElement | null>(null);
  const sync = useCallback(() => {
    const m = mirror.current;
    const b = box.current;
    if (m === null || b === null) return;
    const cs = getComputedStyle(b);
    for (const name of LAYOUT) m.style[name] = cs[name];
    // A bar the box draws takes width from its text; the copy has none, so
    // the same width is kept clear on its right.
    const sides =
      Number.parseFloat(cs.borderLeftWidth) +
      Number.parseFloat(cs.borderRightWidth);
    const bar = Math.max(0, b.offsetWidth - b.clientWidth - sides);
    m.style.paddingRight = `${Number.parseFloat(cs.paddingRight) + bar}px`;
    m.style.top = `${b.offsetTop}px`;
    m.style.left = `${b.offsetLeft}px`;
    m.style.width = `${b.offsetWidth}px`;
    m.style.height = `${b.offsetHeight}px`;
    m.scrollTop = b.scrollTop;
  }, [box]);
  // After the box has fitted its height to the text, before the paint.
  useLayoutEffect(sync);
  useEffect(() => {
    const b = box.current;
    if (b === null) return;
    b.addEventListener("scroll", sync);
    const watch =
      typeof ResizeObserver === "undefined" ? null : new ResizeObserver(sync);
    watch?.observe(b);
    return () => {
      b.removeEventListener("scroll", sync);
      watch?.disconnect();
    };
  }, [box, sync]);
  const parts: (string | ReactElement)[] = [];
  let from = 0;
  for (const s of view.spans) {
    parts.push(view.shown.slice(from, s.shownAt));
    parts.push(
      s.link ? (
        <mark
          key={s.key}
          data-link-shown=""
          // A link reads as one: an underline in the theme's own colour,
          // seen without colour too, with no tint, which marks a name.
          className="bg-transparent text-transparent underline decoration-primary decoration-2 underline-offset-4"
        >
          {view.shown.slice(s.shownAt, s.shownEnd)}
        </mark>
      ) : (
        <mark
          key={s.key}
          data-mention-shown=""
          // A tint and an underline in the theme's own colour: seen without
          // colour too, and the text above keeps its full contrast.
          className="rounded-sm bg-primary/15 text-transparent underline decoration-primary decoration-2 underline-offset-4"
        >
          {view.shown.slice(s.shownAt, s.shownEnd)}
        </mark>
      ),
    );
    from = s.shownEnd;
  }
  // A last empty line still takes its height, as it does in the box.
  parts.push(`${view.shown.slice(from)}​`);
  return (
    <div
      ref={mirror}
      aria-hidden="true"
      data-mention-mirror=""
      className="pointer-events-none absolute overflow-hidden whitespace-pre-wrap rounded-2xl border border-transparent bg-input/50 text-transparent [overflow-wrap:anywhere]"
    >
      {parts}
    </div>
  );
}
