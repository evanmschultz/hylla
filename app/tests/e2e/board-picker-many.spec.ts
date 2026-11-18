import { AxeBuilder } from "./a11y-scan";
import { expect, request, test } from "./protocol-capture";
import { holdNames, releaseNames } from "./work-writes";

/**
 * The "To" list with many sessions in it, against the LIVE devserver:
 * the list grows past the room it has and scrolls, and a
 * scrolling list must be reached and scrolled with the keyboard
 * (axe `scrollable-region-focusable`, WCAG 2.1.1). The real-app run met it
 * once the picker held one more session each run.
 *
 * SEED CONTRACT — the dev server holds and binds its own session names, each
 * named for this run, and nothing else is written. The list offers only the
 * names an agent holds now, so each name stays held until the cases have
 * ended.
 */

const KANBAN_URL = "/kanban.html";
/** More than any window shows at once. */
const SESSIONS = 40;

test.describe("the To list with many sessions", () => {
  let names: string[] = [];

  // biome-ignore lint/correctness/noEmptyPattern: Playwright requires destructuring; this set-up needs no fixtures.
  test.beforeAll(async ({}, workerInfo) => {
    // Each worker holds its own names. All workers share one dev server's
    // holds, so one worker's release would let go of another's names.
    const stamp = `${Date.now().toString(36)}-w${workerInfo.workerIndex}`;
    names = Array.from(
      { length: SESSIONS },
      (_, i) => `e2e-many-${stamp}-${String(i).padStart(2, "0")}`,
    );
    const api = await request.newContext();
    try {
      await holdNames(api, names);
    } finally {
      await api.dispose();
    }
  });

  test.afterAll(async () => {
    const held = names.splice(0);
    if (held.length === 0) return;
    const api = await request.newContext();
    try {
      await releaseNames(api, held);
    } finally {
      await api.dispose();
    }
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
