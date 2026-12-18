import { expect, it } from "vitest";
import { focusKey } from "./e2e/focus-tab";

it.each([
  ["darwin", "chromium", false, "Tab", "Shift+Tab"],
  ["linux", "webkit", false, "Tab", "Shift+Tab"],
  ["darwin", "webkit", true, "Tab", "Shift+Tab"],
  ["darwin", "webkit", false, "Alt+Tab", "Alt+Shift+Tab"],
] as const)("%s %s with ordinary Tab reaching buttons: %s", async (platform, engine, reachesButton, forward, backward) => {
  const probe = async () => reachesButton;
  expect(await focusKey(platform, engine, probe)).toBe(forward);
  expect(await focusKey(platform, engine, probe, true)).toBe(backward);
});
