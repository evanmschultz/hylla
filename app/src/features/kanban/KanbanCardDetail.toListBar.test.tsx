// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import { KeyboardBar } from "@/mobile/KeyboardKeysBar";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  boardCard,
  opened,
  panel,
  pinnedAreaOf,
} from "./recipients.test-support";

// The card and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`). Installed before
// any module loads: some ask the desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  // Until a test's own desktop answers, a command is refused, never null.
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * The phone's bar over the keyboard while the list of who gets it is open
 * from writing in the comment box: it stays for the box, and each of its keys
 * pressed then leaves the box and the list in a sane state.
 */

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

const bar = () => screen.queryByRole("toolbar", { name: "Keyboard keys" });
const key = (name: string) =>
  within(bar() as HTMLElement).getByRole("button", { name });

/** Lets the bar read where focus went: it waits a turn after focus leaves. */
const settle = () =>
  act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });

const FINGER = { pointerType: "touch", isPrimary: true, pointerId: 7 };
const AT = { clientX: 30, clientY: 30 };

/** A finger's tap on `el`, its click held back as WebKit can. */
function tap(el: HTMLElement): void {
  fireEvent.pointerDown(el, { ...FINGER, ...AT, button: 0 });
  fireEvent.touchStart(el, { touches: [AT], changedTouches: [AT] });
  fireEvent.pointerUp(el, { ...FINGER, ...AT });
  fireEvent.touchEnd(el, { touches: [], changedTouches: [AT] });
}

/** The box written in with the bar up, then its label line's list opened by key. */
async function openFromBox() {
  render(<KeyboardBar />);
  panel(boardCard());
  opened();
  const form = screen.getByTestId("kanban-comment-form");
  const box = within(form).getByRole("textbox", {
    name: "Comment",
  }) as HTMLTextAreaElement;
  act(() => box.focus());
  fireEvent.change(box, { target: { value: "Half written" } });
  const shown = bar();
  expect(shown, "the bar, writing").not.toBeNull();
  const line = within(form).getByTestId("composer-to-line");
  fireEvent.keyDown(line, { key: "Enter" });
  const menu = await screen.findByRole("menu");
  await waitFor(() => expect(menu.contains(document.activeElement)).toBe(true));
  await settle();
  return { form, box, line, menu, shown: shown as HTMLElement };
}

describe("the bar over the keyboard, the To list open from writing", () => {
  it("stays for the box while focus is in the list, and through Escape back to the box", async () => {
    const restore = pinnedAreaOf(80);
    try {
      const { box, shown } = await openFromBox();
      expect(bar(), "the bar, focus in the list").toBe(shown);
      expect(key("Bold")).toBeDefined();
      fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
      await waitFor(() => expect(document.activeElement).toBe(box));
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      await settle();
      expect(bar(), "the bar, focus back in the box").toBe(shown);
    } finally {
      restore();
    }
  });

  it("stays for the box through a pick in the list", async () => {
    const restore = pinnedAreaOf(80);
    try {
      const { menu, shown } = await openFromBox();
      fireEvent.click(within(menu).getAllByRole("menuitemcheckbox")[0]);
      await settle();
      expect(bar()).toBe(shown);
    } finally {
      restore();
    }
  });

  // The key is a press outside the list: the list only shuts, and the key's
  // own action does not run. The finger's lift gives focus back to the box.
  it("a Markdown key pressed then only shuts the list, and the box keeps its text and the bar", async () => {
    const restore = pinnedAreaOf(80);
    try {
      const { box, shown } = await openFromBox();
      tap(key("Bold"));
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      expect(document.activeElement).toBe(box);
      expect(box.value).toBe("Half written");
      await settle();
      expect(bar()).toBe(shown);
      fireEvent.click(document.body, AT);
    } finally {
      restore();
    }
  });

  // Hide keyboard hides it, list open or not: the list shuts, and focus goes
  // back to nothing, so the keyboard and the bar go.
  it("Hide keyboard pressed then shuts the list and lets the box go", async () => {
    const restore = pinnedAreaOf(80);
    try {
      const { form, line } = await openFromBox();
      tap(key("Hide keyboard"));
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      await waitFor(() =>
        expect(line.hasAttribute("data-list-active")).toBe(false),
      );
      expect(form.contains(document.activeElement)).toBe(false);
      await settle();
      expect(bar()).toBeNull();
      fireEvent.click(document.body, AT);
    } finally {
      restore();
    }
  });
});
