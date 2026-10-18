/**
 * The marks Find puts on the code in the editor (DL-677 item 5).
 *
 * Drawn as lines round the words, never as a fill behind them: the code
 * keeps its own colours on its own background, so a mark never lowers the
 * contrast a theme gives. Every hit is underlined; the current one is boxed,
 * so it is told apart by shape as well as colour.
 */

import { type Range, StateEffect, StateField } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView } from "@codemirror/view";

export interface FindMarks {
  hits: readonly { from: number; to: number }[];
  /** Index into `hits` of the current one; -1 for none. */
  current: number;
}

/** Sets the marks; an empty `hits` takes them all off. */
export const setFindMarks = StateEffect.define<FindMarks>();

const hit = Decoration.mark({ class: "cm-hylla-find" });
const current = Decoration.mark({ class: "cm-hylla-find-current" });

const marks = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(set, tr) {
    let next = set.map(tr.changes);
    for (const e of tr.effects) {
      if (!e.is(setFindMarks)) continue;
      const ranges: Range<Decoration>[] = [];
      e.value.hits.forEach((h, i) => {
        if (h.to <= h.from) return;
        ranges.push(
          (i === e.value.current ? current : hit).range(h.from, h.to),
        );
      });
      next = Decoration.set(ranges, true);
    }
    return next;
  },
  provide: (f) => EditorView.decorations.from(f),
});

// Sized in em, so the marks grow with the code's own size and its zoom.
const look = EditorView.baseTheme({
  ".cm-hylla-find": {
    textDecoration: "underline 0.125em",
    textUnderlineOffset: "0.2em",
  },
  "&light .cm-hylla-find": { textDecorationColor: "#a16207" },
  "&dark .cm-hylla-find": { textDecorationColor: "#facc15" },
  ".cm-hylla-find-current": {
    outlineStyle: "solid",
    outlineWidth: "0.125em",
    outlineOffset: "0.0625em",
  },
  "&light .cm-hylla-find-current": { outlineColor: "#c2410c" },
  "&dark .cm-hylla-find-current": { outlineColor: "#fb923c" },
});

/** The extension that draws Find's marks; one per editor. */
export const findMarks = [marks, look];
