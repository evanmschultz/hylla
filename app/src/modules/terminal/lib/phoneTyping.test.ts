// @vitest-environment jsdom

import { Terminal } from "@xterm/xterm";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { takePhoneKey } from "./phoneTyping";

beforeAll(() => {
  // jsdom has neither; xterm's open() reaches for both.
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  window.matchMedia ??= (() => ({
    matches: false,
    addListener() {},
    removeListener() {},
    addEventListener() {},
    removeEventListener() {},
  })) as unknown as typeof window.matchMedia;
});

const opened: Terminal[] = [];
afterEach(() => {
  for (const t of opened.splice(0)) t.dispose();
  document.body.innerHTML = "";
});

/** A real xterm, with `handler` as its custom key handler; returns what it sent. */
function terminal(handler: (term: Terminal, e: KeyboardEvent) => boolean): {
  term: Terminal;
  sent: string[];
  field: HTMLTextAreaElement;
} {
  const term = new Terminal();
  opened.push(term);
  const host = document.createElement("div");
  document.body.append(host);
  term.open(host);
  term.attachCustomKeyEventHandler((e) => handler(term, e));
  const sent: string[] = [];
  term.onData((d) => sent.push(d));
  const field = term.textarea;
  if (!field) throw new Error("xterm opened without its input field");
  return { term, sent, field };
}

function key(
  type: string,
  k: string,
  code = k === " " ? 32 : k.toUpperCase().charCodeAt(0),
): KeyboardEvent {
  const e = new KeyboardEvent(type, {
    key: k,
    bubbles: true,
    cancelable: true,
  });
  Object.defineProperty(e, "keyCode", { value: code });
  Object.defineProperty(e, "which", { value: code });
  Object.defineProperty(e, "charCode", {
    value: type === "keypress" ? k.charCodeAt(0) : 0,
  });
  return e;
}

/**
 * One tap of a soft-keyboard key, as WebKit delivers it: a cancelled keydown
 * gets no keypress and inserts nothing; otherwise the character lands in the
 * field and `input` fires — before keyup (as the simulator measured) or after
 * it (`late`), which iOS is free to do.
 */
function tap(field: HTMLTextAreaElement, k: string, late: boolean): void {
  const down = key("keydown", k);
  field.dispatchEvent(down);
  const inserts =
    !down.defaultPrevented && field.dispatchEvent(key("keypress", k));
  const input = () => {
    field.value += k;
    field.dispatchEvent(
      new InputEvent("input", {
        inputType: "insertText",
        data: k,
        bubbles: true,
        composed: true,
      }),
    );
  };
  if (inserts && !late) input();
  field.dispatchEvent(key("keyup", k));
  if (inserts && late) input();
}

const XTERM_ALONE = () => true;
const PHONE = (term: Terminal, e: KeyboardEvent) => !takePhoneKey(term, e);

describe("a phone's space bar", () => {
  // The instrument's positive control: xterm on its own sends a late-landing
  // space twice, which is the doubling seen on the phone.
  it("control: xterm alone sends a space twice when input lands after keyup", () => {
    const { sent, field } = terminal(XTERM_ALONE);
    tap(field, " ", true);
    expect(sent.join("")).toBe("  ");
    expect(field.value).toBe(" ");
  });

  for (const late of [false, true]) {
    it(`one tap sends one space (input ${late ? "after" : "before"} keyup)`, () => {
      const { sent, field } = terminal(PHONE);
      for (const k of ["a", " ", "b", " ", "C", "!"]) tap(field, k, late);
      expect(sent.join("")).toBe("a b C!");
    });
  }

  // What the field holds is what iOS edits: trackpad mode moves a caret
  // through it and double-space turns its end into ". ".
  it("leaves nothing in the hidden field for iOS to act on", () => {
    const { field } = terminal(PHONE);
    for (let i = 0; i < 10; i++) tap(field, " ", true);
    expect(field.value).toBe("");
  });

  it("leaves chords and named keys to xterm", () => {
    const { term, sent, field } = terminal(PHONE);
    const ctrlC = new KeyboardEvent("keydown", {
      key: "c",
      ctrlKey: true,
      bubbles: true,
      cancelable: true,
    });
    Object.defineProperty(ctrlC, "keyCode", { value: 67 });
    expect(takePhoneKey(term, ctrlC)).toBe(false);
    const enter = new KeyboardEvent("keydown", {
      key: "Enter",
      bubbles: true,
      cancelable: true,
    });
    Object.defineProperty(enter, "keyCode", { value: 13 });
    field.dispatchEvent(enter);
    expect(sent).toEqual(["\r"]);
  });

  it("leaves a composing keyboard to xterm's composition handling", () => {
    const { term } = terminal(PHONE);
    const composing = key("keydown", "a", 229);
    expect(takePhoneKey(term, composing)).toBe(false);
    expect(composing.defaultPrevented).toBe(false);
  });
});
