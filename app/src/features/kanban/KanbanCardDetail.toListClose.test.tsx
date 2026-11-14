// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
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
 * How the list of who gets it shuts on a finger's tap outside, opened while
 * writing: the box's marks stay until the finger's lift gives focus back.
 */

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

describe("the pinned box's To row on a narrow screen", () => {
  /** The label line's list opened while writing, by its key, focus still in the box. */
  async function openLineFromBox() {
    const form = screen.getByTestId("kanban-comment-form");
    const box = within(form).getByRole("textbox", { name: "Comment" });
    act(() => box.focus());
    fireEvent.change(box, { target: { value: "Half written" } });
    const line = within(form).getByTestId("composer-to-line");
    fireEvent.keyDown(line, { key: "Enter" });
    const menu = await screen.findByRole("menu");
    await waitFor(() =>
      expect(menu.contains(document.activeElement)).toBe(true),
    );
    // Focus in the list, drawn outside the form: the form is not written in.
    await waitFor(() =>
      expect(form.hasAttribute("data-composer-writing")).toBe(false),
    );
    // Radix listens for a press outside from the next tick on.
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
    return { form, box, line };
  }

  const FINGER_AT = { clientX: 5, clientY: 5 };
  const fingerDown = () =>
    fireEvent.pointerDown(document.body, {
      pointerType: "touch",
      pointerId: 7,
      button: 0,
      ...FINGER_AT,
    });

  // A finger's tap outside gives focus back to the box only as it lifts. Until
  // then the mark stays, so the rows that gave way do not come back for that
  // moment and the box's layout does not unfold.
  it("keeps the mark on the list's button after a finger's tap outside shuts it, until the finger lifts", async () => {
    const area = { room: 80 };
    const restore = pinnedAreaOf(() => area.room);
    try {
      panel(boardCard());
      opened();
      const { form, box, line } = await openLineFromBox();
      expect(form.hasAttribute("data-composer-line")).toBe(true);
      fingerDown();
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      await act(async () => {
        await new Promise((r) => setTimeout(r, 20));
      });
      // The close is done; the finger is still down, focus not back.
      expect(form.contains(document.activeElement)).toBe(false);
      expect(line.hasAttribute("data-list-active")).toBe(true);
      // What the box's layout reads as its list being open.
      expect(
        form.querySelector('[aria-haspopup="menu"][data-list-active]'),
      ).toBe(line);
      area.room = 600;
      opened();
      expect(form.hasAttribute("data-composer-line")).toBe(true);
      fireEvent.touchEnd(document.body, { changedTouches: [FINGER_AT] });
      expect(document.activeElement).toBe(box);
      expect(line.hasAttribute("data-list-active")).toBe(false);
      // The tap's click ends what the tap holds back.
      fireEvent.click(document.body, FINGER_AT);
    } finally {
      restore();
    }
  });

  // The thread gives the box its room while the form is written in. Until the
  // finger's lift gives focus back, the form still counts as written in, or
  // the thread takes its room back for that moment and scrolls away.
  it("keeps the form written in after a finger's tap outside shuts the list, through the lift", async () => {
    const restore = pinnedAreaOf(80);
    try {
      panel(boardCard());
      opened();
      const { form, box } = await openLineFromBox();
      fingerDown();
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      await act(async () => {
        await new Promise((r) => setTimeout(r, 20));
      });
      // The close is done; the finger is still down, focus not back.
      expect(form.contains(document.activeElement)).toBe(false);
      expect(form.hasAttribute("data-composer-writing")).toBe(true);
      fireEvent.touchEnd(document.body, { changedTouches: [FINGER_AT] });
      expect(document.activeElement).toBe(box);
      await act(async () => {
        await new Promise((r) => requestAnimationFrame(() => r(null)));
      });
      expect(form.hasAttribute("data-composer-writing")).toBe(true);
      fireEvent.click(document.body, FINGER_AT);
    } finally {
      restore();
    }
  });

  // A press that ends with no lift, as a scroll cancels it, gives no focus
  // back: the mark goes then, so it never stays for good.
  it("drops the held mark as the finger's press is cancelled", async () => {
    const restore = pinnedAreaOf(80);
    try {
      panel(boardCard());
      opened();
      const { form, line } = await openLineFromBox();
      fingerDown();
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      await act(async () => {
        await new Promise((r) => setTimeout(r, 20));
      });
      expect(line.hasAttribute("data-list-active")).toBe(true);
      expect(form.hasAttribute("data-composer-writing")).toBe(true);
      fireEvent.pointerCancel(document.body, {
        pointerType: "touch",
        pointerId: 7,
      });
      expect(line.hasAttribute("data-list-active")).toBe(false);
      expect(form.contains(document.activeElement)).toBe(false);
      expect(form.hasAttribute("data-composer-writing")).toBe(false);
    } finally {
      restore();
    }
  });

  it("drops the held mark once no lift can still come", async () => {
    const restore = pinnedAreaOf(80);
    try {
      panel(boardCard());
      opened();
      const { form, line } = await openLineFromBox();
      vi.useFakeTimers();
      fingerDown();
      // The list's close, done in a later tick.
      act(() => {
        vi.advanceTimersByTime(20);
      });
      expect(screen.queryByRole("menu")).toBeNull();
      expect(line.hasAttribute("data-list-active")).toBe(true);
      expect(form.hasAttribute("data-composer-writing")).toBe(true);
      act(() => {
        vi.advanceTimersByTime(1000);
      });
      expect(line.hasAttribute("data-list-active")).toBe(false);
      expect(form.contains(document.activeElement)).toBe(false);
      expect(form.hasAttribute("data-composer-writing")).toBe(false);
    } finally {
      vi.useRealTimers();
      restore();
    }
  });

  // Opened from its button, not from writing, a finger's tap gives nothing
  // back as it lifts: the mark goes as the close is done, as for a mouse.
  it("drops the mark at the close after a finger's tap on a list not opened from writing", async () => {
    const restore = pinnedAreaOf(80);
    try {
      panel(boardCard());
      opened();
      const form = screen.getByTestId("kanban-comment-form");
      const line = within(form).getByTestId("composer-to-line");
      act(() => line.focus());
      fireEvent.keyDown(line, { key: "Enter" });
      const menu = await screen.findByRole("menu");
      await waitFor(() =>
        expect(menu.contains(document.activeElement)).toBe(true),
      );
      await act(async () => {
        await new Promise((r) => setTimeout(r, 0));
      });
      fingerDown();
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      await waitFor(() =>
        expect(line.hasAttribute("data-list-active")).toBe(false),
      );
      await waitFor(() =>
        expect(form.hasAttribute("data-composer-writing")).toBe(false),
      );
      fireEvent.touchEnd(document.body, { changedTouches: [FINGER_AT] });
      fireEvent.click(document.body, FINGER_AT);
    } finally {
      restore();
    }
  });
});
