// @vitest-environment jsdom
import { TextBoldIcon } from "@hugeicons/core-free-icons";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { KeyboardBar, useKeyboardKeys } from "./KeyboardKeysBar";

/**
 * A list opened from a field's own form, as the comment box's To list is:
 * its button carries `data-list-active` while it is open and until its close
 * gives focus back. The bar stays for the field all that while.
 */

const BAR_HEIGHT = 53;
let rect: { mockRestore: () => void };

beforeEach(() => {
  // jsdom lays nothing out: the bar is given its height on the phone.
  rect = vi
    .spyOn(HTMLElement.prototype, "getBoundingClientRect")
    .mockImplementation(function (this: HTMLElement) {
      return {
        height: this.hasAttribute("data-keyboard-bar") ? BAR_HEIGHT : 0,
      } as DOMRect;
    });
});

/** Stops a test's watchers, though it failed before reading them. */
let stopWatching = () => {};

afterEach(() => {
  stopWatching();
  stopWatching = () => {};
  cleanup();
  rect.mockRestore();
  delete document.documentElement.dataset.keyboardBar;
  document.documentElement.style.removeProperty("--keyboard-bar-height");
});

const bar = () => screen.queryByRole("toolbar", { name: "Keyboard keys" });

/** Lets the bar read where focus went: it waits a turn after focus leaves. */
const settle = () =>
  act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });

function Form() {
  const declare = useKeyboardKeys([
    { id: "bold", label: "Bold", icon: TextBoldIcon, run: () => {} },
  ]);
  return (
    <form ref={declare}>
      <textarea aria-label="Comment" />
      <button type="button" aria-haspopup="menu">
        To lead
      </button>
    </form>
  );
}

/** The list, drawn outside the form as a menu's portal is. */
function openList(): { trigger: HTMLElement; item: HTMLElement } {
  const trigger = screen.getByRole("button", { name: "To lead" });
  trigger.setAttribute("data-list-active", "");
  const menu = document.createElement("div");
  menu.setAttribute("role", "menu");
  const item = document.createElement("div");
  item.setAttribute("role", "menuitemcheckbox");
  item.tabIndex = -1;
  item.textContent = "lead";
  menu.append(item);
  document.body.append(menu);
  return { trigger, item };
}

/**
 * Watches the page from now on. `done` stops and returns every bar taken
 * off the page, and every value the bar's height took on the root.
 */
function watchBar(): () => { removed: Node[]; heights: string[] } {
  const removed: Node[] = [];
  const styles: string[] = [];
  const root = document.documentElement;
  const takeNodes = (records: MutationRecord[]) => {
    for (const r of records)
      for (const n of r.removedNodes)
        if (
          n instanceof Element &&
          (n.matches("[data-keyboard-bar]") ||
            n.querySelector("[data-keyboard-bar]") !== null)
        )
          removed.push(n);
  };
  const takeStyles = (records: MutationRecord[]) => {
    for (const r of records) styles.push(r.oldValue ?? "");
  };
  const nodes = new MutationObserver(takeNodes);
  nodes.observe(document.body, { childList: true, subtree: true });
  const style = new MutationObserver(takeStyles);
  style.observe(root, {
    attributes: true,
    attributeFilter: ["style"],
    attributeOldValue: true,
  });
  stopWatching = () => {
    nodes.disconnect();
    style.disconnect();
  };
  return () => {
    takeNodes(nodes.takeRecords());
    takeStyles(style.takeRecords());
    nodes.disconnect();
    style.disconnect();
    const heights = [...styles, root.getAttribute("style") ?? ""]
      .map((s) => /--keyboard-bar-height:\s*([^;]+)/.exec(s)?.[1] ?? "")
      .filter((h) => h !== "");
    return { removed, heights };
  };
}

describe("the bar while a list opened from the field's form is open", () => {
  it("stays for the field, the same bar at the same height, while focus is in the list, on the page as it shuts, and back in the field", async () => {
    render(
      <>
        <KeyboardBar />
        <Form />
      </>,
    );
    const box = screen.getByRole("textbox", { name: "Comment" });
    act(() => box.focus());
    const shown = bar();
    expect(shown).not.toBeNull();
    const root = document.documentElement.style;
    expect(root.getPropertyValue("--keyboard-bar-height")).toBe(
      `${BAR_HEIGHT}px`,
    );
    const seen = watchBar();

    // Opened from writing: focus goes into the list.
    const { trigger, item } = openList();
    act(() => item.focus());
    await settle();
    expect(bar(), "the bar, focus in the list").toBe(shown);
    expect(screen.getByRole("button", { name: "Bold" })).toBeDefined();
    expect(root.getPropertyValue("--keyboard-bar-height")).toBe(
      `${BAR_HEIGHT}px`,
    );

    // Shut by a finger outside: the list goes, focus is on the page until
    // the finger lifts, and the mark stays until then.
    act(() => item.closest('[role="menu"]')?.remove());
    await settle();
    expect(document.activeElement).toBe(document.body);
    expect(bar(), "the bar, the list shut, focus on the page").toBe(shown);

    // The lift gives focus back to the box, and the mark goes.
    act(() => box.focus());
    act(() => trigger.removeAttribute("data-list-active"));
    await settle();
    expect(bar(), "the bar, focus back in the box").toBe(shown);
    const { removed, heights } = seen();
    expect(removed, "bars taken off the page").toEqual([]);
    expect(
      heights.filter((h) => h !== `${BAR_HEIGHT}px`),
      "heights the bar's room took on the way",
    ).toEqual([]);
  });

  it("goes once the list's mark goes with focus still on the page", async () => {
    render(
      <>
        <KeyboardBar />
        <Form />
      </>,
    );
    const box = screen.getByRole("textbox", { name: "Comment" });
    act(() => box.focus());
    const { trigger, item } = openList();
    act(() => item.focus());
    act(() => item.closest('[role="menu"]')?.remove());
    await settle();
    // The press ends with no lift, as a scroll cancels it: nothing gives
    // focus back.
    act(() => trigger.removeAttribute("data-list-active"));
    await settle();
    expect(bar()).toBeNull();
  });

  it("goes as focus moves to a button outside any such list", async () => {
    render(
      <>
        <KeyboardBar />
        <Form />
        <button type="button">Elsewhere</button>
      </>,
    );
    const box = screen.getByRole("textbox", { name: "Comment" });
    act(() => box.focus());
    expect(bar()).not.toBeNull();
    act(() => screen.getByRole("button", { name: "Elsewhere" }).focus());
    await settle();
    expect(bar()).toBeNull();
    expect(
      document.documentElement.style.getPropertyValue("--keyboard-bar-height"),
    ).toBe("0px");
  });

  it("goes as the field leaves the page with its list open", async () => {
    const view = render(
      <>
        <KeyboardBar />
        <Form />
      </>,
    );
    const box = screen.getByRole("textbox", { name: "Comment" });
    act(() => box.focus());
    const { item } = openList();
    act(() => item.focus());
    await settle();
    view.rerender(<KeyboardBar />);
    await settle();
    expect(bar()).toBeNull();
    act(() => item.closest('[role="menu"]')?.remove());
  });
});
