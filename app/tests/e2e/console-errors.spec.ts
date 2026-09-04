import { expect, test, type Page } from "@playwright/test";

/**
 * POSITIVE CONTROL for every `toHaveLength(0)` console/page-error assertion in
 * this suite. Those assertions are all negative, so a listener wired to the
 * wrong event, a type filter matching nothing, or a page never attached passes
 * all of them — the machinery they rest on is otherwise unfalsifiable. This
 * spec fires both channels for real and asserts the capture, so breaking the
 * wiring goes RED somewhere.
 *
 * Adds a control; rewrites no consumer.
 */

/** Unique literals, so a capture can be matched exactly rather than by substring. */
const CONSOLE_MARKER = "HYLLA_POSCTL_CONSOLE_ERROR_9f21";
const PAGE_ERROR_MARKER = "HYLLA_POSCTL_PAGE_ERROR_9f21";

/** Mirrors the console half of the suite's collectors: type-filtered text. */
function collectConsoleErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  return errors;
}

/** Mirrors the pageerror half: uncaught page exceptions by message. */
function collectPageErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  return errors;
}

test.describe("console + pageerror collector control", () => {
  test("captures a real console error and a real page error with their text", async ({ page }) => {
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
