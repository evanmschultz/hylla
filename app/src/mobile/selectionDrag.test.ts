// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { hasTextSelection, keepSelectionDrag } from "./selectionDrag";

/** A scroll lock as react-remove-scroll binds it: on the document, cancelling. */
function lockTouchMoves(): () => void {
  const cancel = (e: Event) => e.preventDefault();
  document.addEventListener("touchmove", cancel, { passive: false });
  return () => document.removeEventListener("touchmove", cancel);
}

/** Whether a finger moving over `el` had its move cancelled. */
function moveCancelled(el: Element): boolean {
  const move = new Event("touchmove", { bubbles: true, cancelable: true });
  el.dispatchEvent(move);
  return move.defaultPrevented;
}

function select(node: Node): void {
  const range = document.createRange();
  range.selectNodeContents(node);
  const selection = document.getSelection();
  selection?.removeAllRanges();
  selection?.addRange(range);
}

describe("a selection handle's drag survives a panel's scroll lock", () => {
  let unlock: () => void;
  let release: () => void;
  let text: HTMLElement;
  let field: HTMLTextAreaElement;

  beforeEach(() => {
    document.body.innerHTML =
      "<h4>Which name should the release use?</h4><textarea></textarea>";
    text = document.querySelector("h4") as HTMLElement;
    field = document.querySelector("textarea") as HTMLTextAreaElement;
    unlock = lockTouchMoves();
    release = keepSelectionDrag(window);
  });
  afterEach(() => {
    release();
    unlock();
    document.getSelection()?.removeAllRanges();
    document.body.innerHTML = "";
  });

  it("the lock cancels the move when nothing guards it", () => {
    release();
    select(text);
    expect(moveCancelled(text)).toBe(true);
  });

  it("a move with text selected is not cancelled", () => {
    select(text);
    expect(hasTextSelection(document)).toBe(true);
    expect(moveCancelled(text)).toBe(false);
  });

  it("a move with a field's text selected is not cancelled", () => {
    field.value = "Fjord or Lagom";
    field.focus();
    field.setSelectionRange(0, 5);
    expect(hasTextSelection(document)).toBe(true);
    expect(moveCancelled(field)).toBe(false);
  });

  it("with nothing selected the lock still cancels, so a panel stays put", () => {
    expect(hasTextSelection(document)).toBe(false);
    expect(moveCancelled(text)).toBe(true);
    field.value = "Fjord";
    field.focus();
    field.setSelectionRange(2, 2);
    expect(moveCancelled(field)).toBe(true);
  });

  it("a field type with no text selection reads as none", () => {
    document.body.innerHTML = '<input type="checkbox" />';
    const box = document.querySelector("input") as HTMLInputElement;
    box.focus();
    expect(hasTextSelection(document)).toBe(false);
  });

  it("other touch events are left alone", () => {
    select(text);
    let seen = 0;
    const count = () => seen++;
    document.addEventListener("touchstart", count);
    document.addEventListener("touchend", count);
    text.dispatchEvent(new Event("touchstart", { bubbles: true }));
    text.dispatchEvent(new Event("touchend", { bubbles: true }));
    document.removeEventListener("touchstart", count);
    document.removeEventListener("touchend", count);
    expect(seen).toBe(2);
  });
});
