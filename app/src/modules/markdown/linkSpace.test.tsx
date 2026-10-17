// @vitest-environment jsdom

import { Command, CommandInput, CommandList } from "@/components/ui/command";
import { Input } from "@/components/ui/input";
import type { KanbanLink } from "@/lib/hylla";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { forgetHovered, type PreviewHow } from "./linkSpace";
import { type LinkScope, LinksContext, MarkdownText } from "./MarkdownText";

/**
 * Space previews a linked file like Finder (DL-644 item 6), and has exactly
 * one owner at a time (N15/N16): a focused link owns it for that link; with
 * nothing focused, a hovered link owns it; any other focused element keeps
 * its own Space, whatever the pointer is over.
 */

afterEach(() => {
  cleanup();
  forgetHovered();
  vi.unstubAllGlobals();
});

const FILE: KanbanLink = {
  key: "f1",
  target: { kind: "file", attachment_id: "hylla.work@main/attachment/a1" },
};
const CARD: KanbanLink = {
  key: "c1",
  target: { kind: "card", id: "hylla.work@main/card/there" },
};

/** Card text with a file link and a card link, beside `beside`. */
function shown(beside?: ReactNode) {
  const previews: { key: string; how: PreviewHow; from: HTMLElement }[] = [];
  const opened: string[] = [];
  const scope: LinkScope = {
    links: [FILE, CARD],
    opener: (link) => () => opened.push(link.key),
    previewer: (link) =>
      link.target.kind === "file"
        ? (from, how) => previews.push({ key: link.key, how, from })
        : null,
  };
  const view = render(
    <>
      <LinksContext.Provider value={scope}>
        <MarkdownText
          untrusted
          text={
            "Read [the plan](./ref/f1) or [the card](./ref/c1).\n\nThe end."
          }
        />
      </LinksContext.Provider>
      {beside}
    </>,
  );
  return { ...view, previews, opened };
}

/** Space as the keyboard sends it to `on`; whether its default was taken. */
function space(on: Element, init: KeyboardEventInit = {}): boolean {
  return !fireEvent.keyDown(on, { key: " ", code: "Space", ...init });
}

async function fileLink(): Promise<HTMLElement> {
  await screen.findByText("The end.");
  return screen.getByRole("link", { name: "the plan" });
}

describe("Space on a focused Hylla link", () => {
  it("previews that link, takes the key, and opens nothing", async () => {
    const { previews, opened } = shown();
    const link = await fileLink();
    link.focus();
    expect(space(link)).toBe(true);
    expect(previews).toEqual([{ key: "f1", how: "focus", from: link }]);
    expect(opened).toEqual([]);
  });

  it("held down, previews once: a repeat is taken and does nothing", async () => {
    const { previews } = shown();
    const link = await fileLink();
    link.focus();
    space(link);
    expect(space(link, { repeat: true })).toBe(true);
    expect(previews).toHaveLength(1);
  });

  it("on a card link is the link's own: nothing previews", async () => {
    const { previews } = shown();
    await fileLink();
    const card = screen.getByRole("link", { name: "the card" });
    card.focus();
    expect(space(card)).toBe(false);
    expect(previews).toEqual([]);
  });
});

describe("Space with the pointer over a Hylla link", () => {
  it("T12: with nothing focused, previews the hovered link, once", async () => {
    const { previews } = shown();
    const link = await fileLink();
    fireEvent.pointerOver(link);
    expect(document.activeElement).toBe(document.body);
    expect(space(document.body)).toBe(true);
    expect(previews).toEqual([{ key: "f1", how: "hover", from: link }]);
  });

  it("once the pointer leaves, previews nothing", async () => {
    const { previews } = shown();
    const link = await fileLink();
    fireEvent.pointerOver(link);
    fireEvent.pointerOut(link, { relatedTarget: document.body });
    expect(space(document.body)).toBe(false);
    expect(previews).toEqual([]);
  });

  it("over a card link, previews nothing", async () => {
    const { previews } = shown();
    await fileLink();
    fireEvent.pointerOver(screen.getByRole("link", { name: "the card" }));
    expect(space(document.body)).toBe(false);
    expect(previews).toEqual([]);
  });

  it("P10: a held Space (a repeat) never previews", async () => {
    const { previews } = shown();
    const link = await fileLink();
    fireEvent.pointerOver(link);
    expect(space(document.body, { repeat: true })).toBe(false);
    expect(previews).toEqual([]);
  });

  it("while composing (IME), never previews", async () => {
    const { previews } = shown();
    const link = await fileLink();
    fireEvent.pointerOver(link);
    expect(space(document.body, { isComposing: true })).toBe(false);
    expect(previews).toEqual([]);
  });

  it("F-S6(g): a Space another owner already took is never taken again", async () => {
    const { previews } = shown();
    const link = await fileLink();
    fireEvent.pointerOver(link);
    const before = (e: Event) => e.preventDefault();
    document.body.addEventListener("keydown", before);
    try {
      space(document.body);
    } finally {
      document.body.removeEventListener("keydown", before);
    }
    expect(previews).toEqual([]);
  });

  it("inside a dialog is the dialog's: nothing previews", async () => {
    const { previews } = shown(
      <div role="dialog" aria-label="Another">
        <p>Inside</p>
      </div>,
    );
    const link = await fileLink();
    fireEvent.pointerOver(link);
    expect(space(screen.getByText("Inside"))).toBe(false);
    expect(previews).toEqual([]);
  });

  it("is forgotten when asked, as a closed preview asks", async () => {
    const { previews } = shown();
    const link = await fileLink();
    fireEvent.pointerOver(link);
    forgetHovered();
    expect(space(document.body)).toBe(false);
    expect(previews).toEqual([]);
  });

  it("is forgotten when the link leaves the page", async () => {
    const { previews, unmount } = shown();
    const link = await fileLink();
    fireEvent.pointerOver(link);
    unmount();
    expect(space(document.body)).toBe(false);
    expect(previews).toEqual([]);
  });
});

/**
 * T8-T16 and T16b, as the amendment has them: with the pointer over a link,
 * any focused element keeps its own Space and no preview opens.
 */
describe("any focused element keeps its own Space while a link is hovered", () => {
  const cases: [string, ReactNode, string][] = [
    ["T8 a textarea", <textarea key="t" aria-label="Box" />, "Box"],
    [
      "T9 a code editor's content",
      // biome-ignore lint/a11y/useSemanticElements: CodeMirror's own content element
      <div
        key="cm"
        className="cm-content"
        contentEditable
        role="textbox"
        aria-label="Code"
        tabIndex={0}
        suppressContentEditableWarning
      >
        let a = 1;
      </div>,
      "Code",
    ],
    [
      "T10 the terminal's helper textarea",
      <textarea
        key="x"
        className="xterm-helper-textarea"
        aria-label="Terminal input"
      />,
      "Terminal input",
    ],
    ["T13 a Settings field", <Input key="i" aria-label="Field" />, "Field"],
    [
      "T14 a line number field",
      <Input key="n" type="number" aria-label="Last line" />,
      "Last line",
    ],
    [
      "T15 a select",
      <select key="s" aria-label="Pick">
        <option>One</option>
      </select>,
      "Pick",
    ],
    [
      "T16 a button",
      <button key="b" type="button">
        Send
      </button>,
      "Send",
    ],
    [
      "T16b an element with contenteditable=false",
      <div
        key="ce"
        contentEditable={false}
        role="note"
        // biome-ignore lint/a11y/noNoninteractiveTabindex: a focusable element that edits nothing
        tabIndex={0}
        aria-label="Inert"
      >
        Inert
      </div>,
      "Inert",
    ],
    [
      "a summary",
      <details key="d">
        <summary>More</summary>
        Hidden
      </details>,
      "More",
    ],
    [
      "a tree item",
      <div key="tree" role="tree" aria-label="Files">
        <div role="treeitem" tabIndex={0} aria-selected="false">
          src
        </div>
      </div>,
      "src",
    ],
  ];

  it.each(cases)("%s", async (_name, beside, label) => {
    const { previews } = shown(beside);
    const link = await fileLink();
    fireEvent.pointerOver(link);
    const el =
      screen.queryByLabelText(label) ??
      screen.getByText(label, { selector: "button, summary, [role=treeitem]" });
    el.focus();
    expect(document.activeElement).toBe(el);
    expect(space(el)).toBe(false);
    expect(previews).toEqual([]);
  });

  it("T11 a command input: the picker's and the palette's", async () => {
    // cmdk sizes its list by one; jsdom lays nothing out, so none ever fires.
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe(): void {}
        unobserve(): void {}
        disconnect(): void {}
      },
    );
    Element.prototype.scrollIntoView = () => {};
    const { previews } = shown(
      <Command label="Link to">
        <CommandInput placeholder="Find" />
        <CommandList />
      </Command>,
    );
    const link = await fileLink();
    fireEvent.pointerOver(link);
    const input = screen.getByRole("combobox");
    input.focus();
    expect(space(input)).toBe(false);
    await waitFor(() => expect(previews).toEqual([]));
  });
});
