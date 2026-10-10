// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

// The tabs module pulls in the terminal module, which listens for a desktop
// event as it imports. Only the desktop answers, through Tauri's own IPC mock
// at the true boundary, installed before that import runs. Its events are
// Tauri's own mock; a command is asked of no desktop here, so any is refused
// and a switcher that starts asking fails loud.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(
    (cmd) => {
      throw `the test's desktop has no ${cmd}`;
    },
    { shouldMockEvents: true },
  );
});

const { SpaceSwitcher } = await import("./SpaceSwitcher");
const { useSpaces } = await import("./lib/useSpaces");

afterEach(cleanup);

const noop = () => {};
const props = {
  open: false,
  onOpenChange: noop,
  tabs: [],
  onNewSpace: noop,
  onDeleteSpace: noop,
  onNewTabInSpace: noop,
  onJumpTab: noop,
  onCloseTab: noop,
  onMoveTabToSpace: noop,
  onReorderTab: noop,
  onReorderSpaces: noop,
};

function onSpaceNamed(name: string) {
  useSpaces.getState().hydrate(
    [
      {
        id: "s1",
        name,
        root: null,
        env: { kind: "local" } as never,
        createdAt: 0,
        updatedAt: 0,
      },
    ],
    "s1",
  );
}

// Where room is short the chip is the avatar alone. Half of a surrogate pair
// has no glyph, so a name that opens with an emoji drew the font's
// "no glyph" box in the header (seen in the real app at 170% and 200%).
describe("the compact space chip's letter", () => {
  it("is a whole character of the name, never half of one", () => {
    const name = "\u{1F680} Launch";
    onSpaceNamed(name);
    render(<SpaceSwitcher {...props} compact />);
    const text = screen.getByTestId("space-switcher").textContent ?? "";
    // In `u` mode a whole pair is one code point; only a lone half is Cs.
    expect(/\p{Cs}/u.test(text), JSON.stringify(text)).toBe(false);
    // An icon in place of the letter is fine; a character not in the name is not.
    expect(name.toUpperCase()).toContain(text.toUpperCase());
  });

  // Each is the first thing a person sees in the name, and one grapheme: a
  // code point split would draw half a flag or half of a joined emoji.
  it.each([
    ["\u{1F680} Launch", "\u{1F680}"],
    ["\u{1F1F8}\u{1F1EA} Sweden", "\u{1F1F8}\u{1F1EA}"],
    ["\u{1F469}‍\u{1F4BB} Code", "\u{1F469}‍\u{1F4BB}"],
    ["\u{1F44B}\u{1F3FD} Hello", "\u{1F44B}\u{1F3FD}"],
    ["1️⃣ First", "1️⃣"],
    ["東京 office", "東"],
    ["한국어", "한"],
    ["étude", "É"],
    ["research notes", "R"],
    ["ßeta", "ß"],
  ])("draws %j as %j", (name, want) => {
    onSpaceNamed(name);
    render(<SpaceSwitcher {...props} compact />);
    const chip = screen.getByTestId("space-switcher");
    expect(chip.textContent).toBe(want);
    expect(chip.querySelector('[data-testid="space-avatar-icon"]')).toBeNull();
  });

  // A glyph the system fonts may lack draws as an empty box; an icon does not.
  it.each([
    [" private use"],
    ["\u{E0001} tag"],
    ["# notes"],
    ["→ next"],
    ["́ lone mark"],
    ["   "],
  ])("draws the neutral icon for %j", (name) => {
    onSpaceNamed(name);
    render(<SpaceSwitcher {...props} compact />);
    const chip = screen.getByTestId("space-switcher");
    expect(chip.textContent).toBe("");
    expect(
      chip.querySelector('[data-testid="space-avatar-icon"]'),
    ).not.toBeNull();
  });
});
