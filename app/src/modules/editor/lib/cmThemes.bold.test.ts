// @vitest-environment jsdom

import { forceParsing, syntaxTreeAvailable } from "@codemirror/language";
import { markdown } from "@codemirror/lang-markdown";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it, vi } from "vitest";
import { kanagawa } from "./cmThemes";

let view: EditorView | null = null;

afterEach(() => {
  view?.destroy();
  view = null;
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

/** The weight the page computes for the first element holding `text`. */
function weightOf(text: string): string {
  const host = view?.contentDOM;
  // A heading's span holds its `#` mark too.
  const el = [...(host?.querySelectorAll("span") ?? [])].find((s) =>
    s.textContent?.endsWith(text),
  );
  if (!el) throw new Error(`nothing drew "${text}"`);
  return getComputedStyle(el).fontWeight;
}

function mount(state: EditorState): EditorView {
  const parent = document.createElement("div");
  document.body.append(parent);
  view = new EditorView({ parent, state });
  return view;
}

function assertBoldWeights(editor: EditorView): void {
  // Construction may leave syntax work for the background parser.
  expect(forceParsing(editor, editor.state.doc.length)).toBe(true);
  // jsdom leaves custom properties unresolved, so the declared value shows.
  expect(weightOf("strong")).toBe("var(--code-font-weight-bold, bold)");
  expect(weightOf("Title")).toBe("var(--code-font-weight-bold, bold)");
}

const doc = "# Title\n\nplain **strong** plain";

describe("bold code in the editor", () => {
  it("draws at the Bold weight setting, not a fixed 700", () => {
    const editor = mount(
      EditorState.create({ doc, extensions: [markdown(), kanagawa] }),
    );
    assertBoldWeights(editor);
  });

  it("needs completed parsing before the same weight oracle can read the text", () => {
    const support = markdown();
    const parser = support.language.parser;
    const startParse = parser.startParse.bind(parser);
    let held = true;
    let heldAdvances = 0;
    vi.spyOn(parser, "startParse").mockImplementation((...args) => {
      const real = startParse(...args);
      return {
        get parsedPos() {
          return real.parsedPos;
        },
        get stoppedAt() {
          return real.stoppedAt;
        },
        stopAt(pos: number) {
          real.stopAt(pos);
        },
        advance() {
          // Preserve the real partial-tree path when CodeMirror stops at zero.
          if (held && real.stoppedAt == null) {
            heldAdvances++;
            return null;
          }
          return real.advance();
        },
      };
    });

    let state: EditorState;
    let tick = 0;
    // Model preemption at the parser boundary without a sleep or suite load.
    const clock = vi.spyOn(Date, "now").mockImplementation(() => (tick += 25));
    try {
      state = EditorState.create({ doc, extensions: [support, kanagawa] });
    } finally {
      clock.mockRestore();
    }
    const editor = mount(state);
    expect(heldAdvances).toBeGreaterThan(0);
    expect(syntaxTreeAvailable(editor.state, editor.state.doc.length)).toBe(
      false,
    );
    expect(() => weightOf("strong")).toThrow('nothing drew "strong"');

    held = false;
    // The same oracle must complete the real parse before it reads the weights.
    assertBoldWeights(editor);
    expect(syntaxTreeAvailable(editor.state, editor.state.doc.length)).toBe(
      true,
    );
  });
});
