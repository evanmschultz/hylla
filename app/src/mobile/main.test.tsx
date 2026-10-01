// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from "vitest";

// The bootstrap is the subject; what it mounts is not.
vi.mock("./MobileApp", () => ({ MobileApp: () => null }));
vi.mock("./MobileShell", () => ({
  MobileShell: ({ children }: { children: React.ReactNode }) => children,
}));
vi.mock("./QuestionLinks", () => ({ QuestionLinks: () => null }));
vi.mock("./mobileTheme", () => ({ applyMobileTheme: () => {} }));

describe("the phone's bootstrap", () => {
  afterEach(() => {
    document.getSelection()?.removeAllRanges();
    document.body.innerHTML = "";
  });

  it("guards a selection handle's drag against a panel's scroll lock", async () => {
    document.body.innerHTML =
      '<div id="mobile-root"></div><h4>Which name should the release use?</h4>';
    const text = document.querySelector("h4") as HTMLElement;
    // A scroll lock as react-remove-scroll binds it: on the document, cancelling.
    const cancel = (e: Event) => e.preventDefault();
    document.addEventListener("touchmove", cancel, { passive: false });
    const moveCancelled = () => {
      const move = new Event("touchmove", { bubbles: true, cancelable: true });
      text.dispatchEvent(move);
      return move.defaultPrevented;
    };
    const range = document.createRange();
    range.selectNodeContents(text);
    document.getSelection()?.addRange(range);
    const before = moveCancelled();

    await import("./main");

    const after = moveCancelled();
    document.removeEventListener("touchmove", cancel);
    expect([before, after]).toEqual([true, false]);
  });
});
