// @vitest-environment jsdom

import { markdown } from "@codemirror/lang-markdown";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it } from "vitest";
import { kanagawa } from "./cmThemes";

let view: EditorView | null = null;

afterEach(() => {
  view?.destroy();
  view = null;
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

describe("bold code in the editor", () => {
  it("draws at the Bold weight setting, not a fixed 700", () => {
    const parent = document.createElement("div");
    document.body.append(parent);
    view = new EditorView({
      parent,
      state: EditorState.create({
        doc: "# Title\n\nplain **strong** plain",
        extensions: [markdown(), kanagawa],
      }),
    });
    // jsdom leaves custom properties unresolved, so the declared value shows.
    expect(weightOf("strong")).toBe("var(--code-font-weight-bold, bold)");
    expect(weightOf("Title")).toBe("var(--code-font-weight-bold, bold)");
  });
});
