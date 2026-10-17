/**
 * How a linked file's lines are drawn in its full view: the linked range
 * marked, and long lines wrapped with a hanging indent (N3).
 *
 * CodeMirror's `lineWrapping` breaks at spaces first. Each line then gets a
 * hang of its own indent plus two, never less and with no cap, so every
 * continuation row starts right of its own line's first character and never
 * reads as a shallower statement. A token splits only when it is wider than
 * the room a continuation has. The line number is drawn on a line's first
 * row only, as CodeMirror's gutter already draws it.
 */

import { type Extension, RangeSetBuilder } from "@codemirror/state";
import {
  Decoration,
  type DecorationSet,
  EditorView,
  GutterMarker,
  gutterLineClass,
  ViewPlugin,
  type ViewUpdate,
} from "@codemirror/view";

/** The columns a line's continuation rows start at: its indent plus two. */
export function hangOf(line: string, tabSize: number): number {
  let col = 0;
  for (const ch of line) {
    if (ch === " ") col += 1;
    else if (ch === "\t") col += tabSize - (col % tabSize);
    else break;
  }
  return col + 2;
}

/**
 * The width of one space in the editor's own font, set on the editor as
 * `--hang-space`. A column is a space's width, which `ch` (the width of a
 * zero) is not in every font, so the hang is measured, never assumed.
 */
const HANG_SPACE = "--hang-space";
/** Spaces measured at once, so a fraction of a pixel per space still shows. */
const PROBE_SPACES = 64;

const spaceWidth = ViewPlugin.fromClass(
  class {
    constructor(readonly view: EditorView) {
      this.measure();
    }
    update(u: ViewUpdate): void {
      if (u.geometryChanged) this.measure();
    }
    measure(): void {
      this.view.requestMeasure({
        read: (view) => {
          // In the scroller, beside the content: CodeMirror watches only
          // the content for changes of its own.
          const probe = document.createElement("span");
          probe.style.cssText =
            "position:absolute;visibility:hidden;white-space:pre;left:0;top:0";
          probe.textContent = " ".repeat(PROBE_SPACES);
          view.scrollDOM.appendChild(probe);
          const width = probe.getBoundingClientRect().width / PROBE_SPACES;
          probe.remove();
          return width;
        },
        write: (width, view) => {
          if (width > 0) view.dom.style.setProperty(HANG_SPACE, `${width}px`);
        },
      });
    }
  },
);

function hangs(view: EditorView): DecorationSet {
  const built = new RangeSetBuilder<Decoration>();
  const tab = view.state.tabSize;
  for (const { from, to } of view.visibleRanges) {
    let pos = from;
    while (pos <= to) {
      const line = view.state.doc.lineAt(pos);
      const n = hangOf(line.text, tab);
      const by = `calc(var(${HANG_SPACE}, 1ch) * ${n})`;
      built.add(
        line.from,
        line.from,
        Decoration.line({
          attributes: {
            style: `padding-left:${by};text-indent:calc(${by} * -1)`,
            "data-hang": String(n),
          },
        }),
      );
      pos = line.to + 1;
    }
  }
  return built.finish();
}

/** Long lines wrapped, each hanging at its own indent plus two. */
export function hangingWrap(): Extension {
  return [
    EditorView.lineWrapping,
    spaceWidth,
    ViewPlugin.fromClass(
      class {
        decorations: DecorationSet;
        constructor(view: EditorView) {
          this.decorations = hangs(view);
        }
        update(u: ViewUpdate): void {
          if (u.docChanged || u.viewportChanged || u.geometryChanged) {
            this.decorations = hangs(u.view);
          }
        }
      },
      { decorations: (v) => v.decorations },
    ),
  ];
}

class LinkedNumber extends GutterMarker {
  override elementClass = "cm-linked-gutter";
}
const LINKED_NUMBER = new LinkedNumber();

/** The lines `start` to `end`, marked in the text and in the gutter. */
export function linkedRange(start: number, end: number): Extension {
  const inRange = (n: number, lines: number) =>
    n >= start && n <= Math.min(end, lines);
  return [
    EditorView.decorations.compute(["doc"], (state) => {
      const built = new RangeSetBuilder<Decoration>();
      for (let n = start; inRange(n, state.doc.lines); n++) {
        const line = state.doc.line(n);
        built.add(
          line.from,
          line.from,
          Decoration.line({ class: "cm-linked-line" }),
        );
      }
      return built.finish();
    }),
    gutterLineClass.compute(["doc"], (state) => {
      const built = new RangeSetBuilder<GutterMarker>();
      for (let n = start; inRange(n, state.doc.lines); n++) {
        const line = state.doc.line(n);
        built.add(line.from, line.from, LINKED_NUMBER);
      }
      return built.finish();
    }),
    EditorView.theme({
      // The theme's own colours only (DL-652): the accent behind the range,
      // the primary as its edge.
      // Half the accent, so no code colour reads fainter in the range than
      // outside it.
      ".cm-linked-line": {
        backgroundColor: "color-mix(in srgb, var(--accent) 50%, transparent)",
        boxShadow: "inset calc(var(--spacing) * 0.5) 0 0 var(--primary)",
      },
      ".cm-linked-gutter": {
        fontWeight: "var(--weight-bold)",
        color: "var(--foreground)",
        opacity: "1 !important",
      },
    }),
  ];
}
