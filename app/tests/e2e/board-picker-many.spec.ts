import { AxeBuilder } from "./a11y-scan";
import { expect, test } from "./protocol-capture";
import {
  type ConnectedSession,
  connectSession,
  settingsSet,
} from "./work-writes";

/**
 * The "To" list with many sessions in it, against the LIVE devserver:
 * the list grows past the room it has and scrolls, and a
 * scrolling list must be reached and scrolled with the keyboard
 * (axe `scrollable-region-focusable`, WCAG 2.1.1). The real-app run met it
 * once the picker held one more session each run.
 *
 * SEED CONTRACT — declares `board.channel` so a session can connect, then
 * connects its own sessions, each named for this run, and writes nothing
 * else. The list offers only the names an agent holds now, so each session
 * stays connected until the case has ended.
 */

const KANBAN_URL = "/kanban.html";
/** More than any window shows at once. */
const SESSIONS = 40;
/**
 * The one project this spec runs in. Each held name is a live `hylla serve`,
 * so running it in every project would start that many serves per project.
 * WebKit at a desktop size is the engine and the size the desktop app shows
 * this list in.
 */
const PROJECT = "webkit-1280x800";

test.describe("the To list with many sessions", () => {
  let names: string[] = [];
  const sessions: ConnectedSession[] = [];

  // biome-ignore lint/correctness/noEmptyPattern: Playwright requires destructuring; this set-up needs no fixtures.
  test.beforeAll(async ({}, workerInfo) => {
    if (workerInfo.project.name !== PROJECT) return;
    // Each worker holds its own names: a name another worker still holds
    // would refuse this one's session.
    const stamp = `${Date.now().toString(36)}-w${workerInfo.workerIndex}`;
    names = Array.from(
      { length: SESSIONS },
      (_, i) => `e2e-many-${stamp}-${String(i).padStart(2, "0")}`,
    );
    // A session connects only on a board that declares how its channel polls.
    settingsSet("board.channel", { poll_interval_ms: 2000 });
    // They start together: one after another would take past the set-up's
    // time. Each that started is kept, so the end below reaches it even when
    // another's start failed.
    const starts = await Promise.allSettled(
      names.map((name) => connectSession(name)),
    );
    for (const s of starts)
      if (s.status === "fulfilled") sessions.push(s.value);
    const refused = starts.find(
      (s): s is PromiseRejectedResult => s.status === "rejected",
    );
    if (refused !== undefined) throw refused.reason;
  });

  test.afterAll(async () => {
    await Promise.all(sessions.splice(0).map((s) => s.end()));
  });

  test("scrolls, and is reached and scrolled by keyboard", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== PROJECT,
      `forty live sessions run in ${PROJECT} only`,
    );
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
