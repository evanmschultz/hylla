// @vitest-environment jsdom

import { afterEach, describe, expect, it } from "vitest";
import { focusBeforePush, focusToReturnTo } from "./boardReturn";

afterEach(() => {
  document.body.replaceChildren();
});

/** A bell button and the list it opened, holding one row. */
function bellWithRow(): { bell: HTMLButtonElement; row: HTMLButtonElement } {
  const bell = document.createElement("button");
  bell.setAttribute("aria-label", "Agent notifications");
  bell.setAttribute("aria-controls", "bell-list");
  const list = document.createElement("div");
  list.setAttribute("role", "dialog");
  list.id = "bell-list";
  const row = document.createElement("button");
  row.textContent = "Question · Ship it?";
  list.append(row);
  document.body.append(bell, list);
  return { bell, row };
}

describe("where focus goes back after ‹ on a card a push opened (Rule Zero)", () => {
  it("is the control the person was on", () => {
    const tab = document.createElement("button");
    document.body.append(tab);
    expect(focusToReturnTo(tab)).toBe(tab);
  });

  it("is the bell, never its row, when a bell row opened the card: the list closes, and the row with it", () => {
    const { bell, row } = bellWithRow();
    expect(focusToReturnTo(row)).toBe(bell);
  });

  it("is the bell when the list closed before the push was read, and focus had already fallen to the page", () => {
    const { bell, row } = bellWithRow();
    // Read as the row took focus, while its list was open and named by the
    // bell; Radix names the list only while it is open.
    const remembered = focusToReturnTo(row);
    row.closest('[role="dialog"]')?.remove();
    bell.removeAttribute("aria-controls");
    expect(focusBeforePush(document.body, remembered)).toBe(bell);
    // Focus still on a control: that control, whatever was focused before.
    const tab = document.createElement("button");
    document.body.append(tab);
    expect(focusBeforePush(tab, remembered)).toBe(tab);
  });

  it("is nothing to go back to when focus was on the page itself", () => {
    expect(focusToReturnTo(document.body)).toBeNull();
    expect(focusToReturnTo(null)).toBeNull();
  });
});
