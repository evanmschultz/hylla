// @vitest-environment jsdom

import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MarkdownPreviewPane } from "./MarkdownPreviewPane";

/**
 * A Markdown file has no item `links`, so `./ref/<key>` in it means nothing:
 * the file view shows its words and nothing in them can be pressed.
 */

const FILE = "See [x](./ref/r1) here.\n\nThe end.";

beforeEach(() => {
  mockWindows("main");
  mockIPC((cmd) => {
    if (cmd === "fs_read_file") {
      return { kind: "text", content: FILE, size: FILE.length };
    }
    throw `the test's desktop has no ${cmd}`;
  });
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

describe("a Markdown file's preview", () => {
  it("draws `./ref/r1` as words: no link, no button, and a press does nothing", async () => {
    const open = vi.fn();
    vi.stubGlobal("open", open);
    const before = window.location.href;
    const { container } = render(
      <MarkdownPreviewPane path="/p/notes.md" visible onSetView={vi.fn()} />,
    );
    await screen.findByText("The end.");
    const words = screen.getByText("x");
    // The file's text, not the pane's own Rendered / Raw switch.
    const text = container.querySelector(".select-text") as HTMLElement;
    expect(text.contains(words)).toBe(true);
    expect(
      text.querySelectorAll("a, button, [role=link], [role=button]"),
    ).toHaveLength(0);
    fireEvent.click(words);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(open).not.toHaveBeenCalled();
    expect(window.location.href).toBe(before);
  });

  // In a narrow pane a switch laid over the corner covered the first line.
  it("puts its Rendered / Raw switch on a line of its own, above the text", async () => {
    const { container } = render(
      <MarkdownPreviewPane path="/p/notes.md" visible onSetView={vi.fn()} />,
    );
    await screen.findByText("The end.");
    const choice = screen.getByRole("group", { name: "Show Markdown as" });
    const text = container.querySelector(".select-text") as HTMLElement;
    expect(choice.className.split(/\s+/)).not.toContain("absolute");
    expect(
      choice.compareDocumentPosition(text) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(choice.closest(".overflow-auto")).toBeNull();
  });
});
