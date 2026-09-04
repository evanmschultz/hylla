import { expect, test } from "@playwright/test";
import { collectConsoleErrors, collectPageErrors } from "./console-collectors";

/**
 * POSITIVE CONTROL for `console-collectors.ts`, which every `toHaveLength(0)`
 * console/page-error assertion in this suite now runs through. Those assertions
 * are all negative, so a listener wired to the wrong event or a type filter
 * matching nothing passes all of them — the shared machinery is otherwise
 * unfalsifiable. This spec fires both channels for real and asserts the capture,
 * so breaking that module goes RED here.
 *
 * A copy that defines its own listeners is outside this control's reach.
 */

/** Unique literals, so a capture can be matched exactly rather than by substring. */
const CONSOLE_MARKER = "HYLLA_POSCTL_CONSOLE_ERROR_9f21";
const PAGE_ERROR_MARKER = "HYLLA_POSCTL_PAGE_ERROR_9f21";

test.describe("console + pageerror collector control", () => {
  test("captures a real console error and a real page error with their text", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "collector wiring is viewport-agnostic; runs once",
    );
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);

    // The real app over the live backend, not `about:blank`: the collectors
    // under control are only ever attached to this page.
    await page.goto("/");
    await expect(page.locator("#root")).toBeAttached();

    // Provoked FROM THE PAGE, so the whole listener path runs. No Tauri stub:
    // assertions here are positive, so the shell's own mount errors are
    // harmless noise rather than something to paper over.
    await page.evaluate((marker) => console.error(marker), CONSOLE_MARKER);
    // Thrown out of a timer, because a throw inside `evaluate` is reported to
    // the caller and never reaches `pageerror` as an uncaught exception.
    await page.evaluate((marker) => {
      setTimeout(() => {
        throw new Error(marker);
      }, 0);
    }, PAGE_ERROR_MARKER);

    // Polled: both channels arrive over CDP after the provoking call returns.
    // `toContain` on an array is element equality, so a longer neighbouring
    // message cannot satisfy either assertion.
    await expect.poll(() => consoleErrors).toContain(CONSOLE_MARKER);
    await expect.poll(() => pageErrors).toContain(PAGE_ERROR_MARKER);
  });
});
