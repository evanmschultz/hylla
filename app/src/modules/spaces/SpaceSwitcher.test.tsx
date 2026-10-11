// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The tabs module pulls in the terminal module, which listens for a desktop
// event as it imports. Only the desktop answers, through Tauri's own IPC mock
// at the true boundary, installed before that import runs. Its events are
// Tauri's own mock. Going to a space saves which one is open in the desktop's
// app store, which answers nothing; any other command is refused, so a
// switcher that starts asking for something new fails loud.
const saved = await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  const writes: Record<string, unknown>[] = [];
  mocks.mockWindows("main");
  mocks.mockIPC(
    (cmd, args) => {
      if (cmd !== "hylla_app_store_set")
        throw `the test's desktop has no ${cmd}`;
      writes.push(args as Record<string, unknown>);
      return null;
    },
    { shouldMockEvents: true },
  );
  return writes;
});

const { SpaceSwitcher } = await import("./SpaceSwitcher");
const { useSpaces } = await import("./lib/useSpaces");

afterEach(cleanup);

beforeEach(() => {
  useSpaces.getState().hydrate(
    [
      {
        id: "s1",
        name: "Default",
        root: null,
        env: { kind: "local" } as never,
        createdAt: 0,
        updatedAt: 0,
      },
    ],
    "s1",
  );
});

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

const trigger = () => screen.getByTestId("space-switcher");

// jsdom lays nothing out, so these lock the rules that keep the name from
// being squeezed; the real app's screenshots show what they draw.
describe("the space switcher's button", () => {
  it("shows the whole name and never shrinks, with room", () => {
    render(<SpaceSwitcher {...props} />);
    const b = trigger();
    expect(b.textContent).toBe("Default");
    expect(b.classList.contains("shrink-0")).toBe(true);
    expect(b.classList.contains("shrink")).toBe(false);
  });

  it("shows the avatar, not a squeezed name, when room is short", () => {
    render(<SpaceSwitcher {...props} compact />);
    const b = trigger();
    expect(b.textContent).toBe("D");
    expect(b.querySelector(".truncate")).toBeNull();
    expect(b.classList.contains("shrink-0")).toBe(true);
    // The raw accent is under 4.5:1 on its own tint in the light theme
    // (measured in the real app); the letter leans on the foreground.
    const letter = b.querySelector("span") as HTMLElement;
    expect(letter.getAttribute("style")).toMatch(
      /color:\s*color-mix\(in oklch, var\(--primary\) 30%, var\(--foreground\)\)/,
    );
  });

  it("is named for the space it is on, either way", () => {
    for (const compact of [false, true]) {
      render(<SpaceSwitcher {...props} compact={compact} />);
      expect(
        screen.getByRole("button", { name: "Spaces: Default" }),
      ).toBeTruthy();
      cleanup();
    }
  });
});

// DL-564: a space's row is a tree row, as a folder's is in the file tree. A
// press on the row goes to the space; its arrow alone shows or hides its tabs.
describe("a space's row in the list", () => {
  const TWO = [
    {
      id: "s1",
      name: "Default",
      root: null,
      env: { kind: "local" } as never,
      createdAt: 0,
      updatedAt: 0,
    },
    {
      id: "s2",
      name: "Review",
      root: null,
      env: { kind: "local" } as never,
      createdAt: 0,
      updatedAt: 0,
    },
  ];
  beforeEach(() => {
    useSpaces.getState().hydrate(TWO, "s1");
  });

  it("its arrow says what it opens and whether it is open, and opens it without going there", () => {
    const onOpenChange = vi.fn();
    render(<SpaceSwitcher {...props} open onOpenChange={onOpenChange} />);
    // The space it is on starts open; the other folded.
    const here = screen.getByRole("button", { name: "Hide tabs in Default" });
    expect(here.getAttribute("aria-expanded")).toBe("true");
    const there = screen.getByRole("button", { name: "Show tabs in Review" });
    expect(there.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(there);
    expect(there.getAttribute("aria-expanded")).toBe("true");
    expect(there.getAttribute("aria-label")).toBe("Hide tabs in Review");
    // Still on Default, and the list still open.
    expect(useSpaces.getState().activeId).toBe("s1");
    expect(onOpenChange).not.toHaveBeenCalled();
  });

  it("a press on the row goes to its space", () => {
    const onOpenChange = vi.fn();
    render(<SpaceSwitcher {...props} open onOpenChange={onOpenChange} />);
    const row = screen
      .getByText("Review")
      .closest<HTMLElement>('[data-drop="space"]');
    if (row === null) throw new Error("Review has no row");
    // jsdom has no pointer capture; the row asks for it as a drag may start.
    row.setPointerCapture = () => {};
    row.releasePointerCapture = () => {};
    saved.length = 0;
    fireEvent.pointerDown(row, { button: 0, pointerId: 1 });
    fireEvent.pointerUp(row, { button: 0, pointerId: 1 });
    expect(useSpaces.getState().activeId).toBe("s2");
    expect(onOpenChange).toHaveBeenCalledWith(false);
    // Saved on the desktop, so a relaunch opens on it.
    expect(saved).toEqual([{ store: "spaces", key: "activeId", value: "s2" }]);
  });

  // jsdom lays nothing out: this says what the arrow is asked to be, and the
  // phone's own screenshots show it drawn.
  it("on a phone, its arrow is a finger's size", () => {
    vi.stubEnv("MODE", "mobile");
    try {
      render(<SpaceSwitcher {...props} open />);
      const arrow = screen.getByRole("button", { name: "Show tabs in Review" });
      expect(arrow.className.split(/\s+/)).toContain("size-(--touch-target)");
    } finally {
      vi.unstubAllEnvs();
    }
  });

  it("is never a fold bar", () => {
    render(<SpaceSwitcher {...props} open />);
    expect(document.querySelector("[data-fold-bar]")).toBeNull();
  });
});
