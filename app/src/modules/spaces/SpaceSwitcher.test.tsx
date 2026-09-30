// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The tabs module pulls in the terminal module, which registers a Tauri event
// listener at IMPORT time. Hoisted so the shell exists before that import runs.
vi.hoisted(() => {
  (globalThis as Record<string, unknown>).__TAURI_INTERNALS__ = {
    transformCallback: (cb: unknown) => cb,
    invoke: async () => null,
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { windowLabel: "main", label: "main" },
    },
  };
  (globalThis as Record<string, unknown>).__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener: () => {},
  };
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
