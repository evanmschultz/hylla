import { expect, it } from "vitest";
import { focusKey } from "./e2e/focus-tab";

it("keeps ordinary Tab in both directions when it reaches buttons", () => {
  expect(focusKey(true)).toBe("Tab");
  expect(focusKey(true, true)).toBe("Shift+Tab");
});

it("uses Option in both directions when WebKit skips buttons", () => {
  expect(focusKey(false)).toBe("Alt+Tab");
  expect(focusKey(false, true)).toBe("Alt+Shift+Tab");
});
