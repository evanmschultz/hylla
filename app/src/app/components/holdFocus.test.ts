// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from "vitest";
import { holdFocus } from "./holdFocus";

function setup() {
  const target = document.createElement("section");
  target.tabIndex = -1;
  const thief = document.createElement("textarea");
  document.body.append(target, thief);
  return { target, thief };
}

afterEach(() => {
  vi.useRealTimers();
  document.body.replaceChildren();
});

describe("holdFocus", () => {
  it("takes focus back from a late grab", () => {
    vi.useFakeTimers();
    const { target, thief } = setup();
    holdFocus(target);
    expect(document.activeElement).toBe(target);
    vi.advanceTimersByTime(60);
    thief.focus();
    expect(document.activeElement).toBe(target);
  });

  it("lets go at the user's next key press", () => {
    const { target, thief } = setup();
    holdFocus(target);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab" }));
    thief.focus();
    expect(document.activeElement).toBe(thief);
  });

  it("lets go once its time is up", () => {
    vi.useFakeTimers();
    const { target, thief } = setup();
    holdFocus(target, 100);
    vi.advanceTimersByTime(101);
    thief.focus();
    expect(document.activeElement).toBe(thief);
  });
});
