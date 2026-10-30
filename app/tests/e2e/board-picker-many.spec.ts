import { AxeBuilder } from "./a11y-scan";
import { expect, test } from "./protocol-capture";
import { connectSession, settingsSet } from "./work-writes";

/**
 * The "To" list with many sessions in it, against the LIVE devserver
 * (HYLLA.md §9): the list grows past the room it has and scrolls, and a
 * scrolling list must be reached and scrolled with the keyboard
 * (axe `scrollable-region-focusable`, WCAG 2.1.1). The real-app run met it
 * once the picker held one more session each run.
 *
 * SEED CONTRACT — declares `board.channel` so a session can connect, then
 * connects its own sessions, each named for this run, and writes nothing
 * else.
 */

const KANBAN_URL = "/kanban.html";
/** More than any window shows at once. */
const SESSIONS = 40;

test.describe("the To list with many sessions", () => {
  const stamp = Date.now().toString(36);
  const names = Array.from(
    { length: SESSIONS },
    (_, i) => `e2e-many-${stamp}-${String(i).padStart(2, "0")}`,
  );

  test.beforeAll(() => {
    // A session connects only on a board that declares how its channel polls.
    settingsSet("board.channel", { poll_interval_ms: 2000 });
    for (const name of names) connectSession(name);
  });

  test("scrolls, and is reached and scrolled by keyboard", async ({
    page,
  }, testInfo) => {
    await page.goto(KANBAN_URL);
    await page.getByTestId("kanban-new-card-open").click();
    const form = page.getByTestId("kanban-new-card-form");
    await form
      .locator(
        '[data-testid="composer-to-add"]:visible, [data-testid="composer-to-folded"]:visible',
      )
      .first()
      .click();
    const menu = page.getByRole("menu").first();
    await expect(menu).toBeVisible();
    // Every session is offered, so the list is longer than its room.
    for (const name of [names[0], names[SESSIONS - 1]])
      await expect(
        menu.getByRole("menuitemcheckbox", { name, exact: true }),
      ).toHaveCount(1);
    await expect
      .poll(() => menu.evaluate((m) => m.scrollHeight > m.clientHeight))
      .toBe(true);
    // Settled before it is read: the list's entrance is a fade.
    await menu.evaluate((m) =>
      Promise.all(m.getAnimations({ subtree: true }).map((a) => a.finished)),
    );
    await page.screenshot({
      path: testInfo.outputPath(`many-sessions-${testInfo.project.name}.png`),
    });
    const axe = await new AxeBuilder({ page })
      .include('[role="menu"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    // The keyboard reaches the list's last entry, and the list scrolls to it.
    await page.keyboard.press("End");
    const entries = menu.locator('[role^="menuitem"]');
    await expect(entries.last()).toBeFocused();
    await expect(entries.last()).toBeInViewport();
    await expect
      .poll(() => menu.evaluate((m) => m.scrollTop))
      .toBeGreaterThan(0);
    // And back to the first, scrolled back up.
    await page.keyboard.press("Home");
    await expect(entries.first()).toBeFocused();
    await expect.poll(() => menu.evaluate((m) => m.scrollTop)).toBe(0);
  });
});
