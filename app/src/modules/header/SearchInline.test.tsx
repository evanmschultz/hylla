// @vitest-environment jsdom

import type { EditorPaneHandle } from "@/modules/editor";
import { cleanup, render, screen } from "@testing-library/react";
import type { SearchAddon } from "@xterm/addon-search";
import { afterEach, describe, expect, it } from "vitest";
import { SearchInline, type SearchTarget } from "./SearchInline";

afterEach(cleanup);

const none = () => {};
const terminal: SearchTarget = {
  kind: "terminal",
  addon: {
    findNext: () => false,
    findPrevious: () => false,
    clearDecorations: none,
  } as unknown as SearchAddon,
  focus: none,
};
const editor: SearchTarget = {
  kind: "editor",
  handle: {
    setQuery: none,
    clearQuery: none,
    findNext: none,
    findPrevious: none,
  } as unknown as EditorPaneHandle,
  focus: none,
};
const history: SearchTarget = {
  kind: "git-history",
  handle: { setQuery: none, clearQuery: none },
  focus: none,
};

/** The surface whose own size the open find field draws from, or null. */
function surfaceOfField(): string | null {
  return (
    screen
      .getByRole("textbox")
      .closest("[data-font-surface]")
      ?.getAttribute("data-font-surface") ?? null
  );
}

// DL-599: a terminal's or an editor's find bar is its chrome, drawn from that
// view's own size; any other search is the window's.
describe("the find field takes the size of what it searches", () => {
  it.each([
    ["a terminal", terminal, "terminal"],
    ["an editor", editor, "editor"],
    ["the git history", history, null],
  ] as const)("searching %s", (_what, target, surface) => {
    render(<SearchInline target={target} />);
    expect(surfaceOfField()).toBe(surface);
  });
});
