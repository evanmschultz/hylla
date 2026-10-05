import AxeBuilder from "@axe-core/playwright";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { BACKEND_URL, backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";

/**
 * A board card moved and archived from its one "Card actions" control
 * (DL-434 item 2, DL-432, DL-414 item 4) against the LIVE devserver. The
 * phone app renders this same screen, so every viewport runs it, WebKit's
 * too.
 *
 * SEED CONTRACT — `fixtures/e2e-seed-board.json` writes, per viewport
 * project, one card keyed `e2e-move-<project>` and one keyed
 * `e2e-archive-<project>`, both in Backlog with no thread, so each project
 * changes ITS OWN cards and no other spec reads them.
 */

const KANBAN_URL = "/kanban.html";

interface FreeCard {
  id: string;
  title: string;
  column: string;
}

async function seeded(
  page: Page,
  key: string,
  project: string,
): Promise<FreeCard | undefined> {
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  return ((await res.json()) as { free_cards: FreeCard[] }).free_cards.find(
    (c) => c.id.endsWith(`/${key}-${project}`),
  );
}

async function openCard(page: Page, card: FreeCard): Promise<Locator> {
  await page.goto(KANBAN_URL);
  const button = page.locator(`[data-board-card-id="${card.id}"]`);
  await expect(button).toBeVisible({ timeout: 30_000 });
  await button.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toBeVisible();
  return detail;
}

/**
 * Opens the card's one actions control and picks `row` in its menu, or a
 * column, in the window "Move to…" opens.
 */
async function pick(page: Page, detail: Locator, row: string): Promise<void> {
  await detail.getByRole("button", { name: "Card actions" }).click();
  const menu = page.getByRole("menu");
  await expect(menu).toBeVisible();
  const item = menu.getByRole("menuitem", { name: row, exact: true });
  if ((await item.count()) > 0) {
    await item.click();
  } else {
    await menu.getByRole("menuitem", { name: "Move to…", exact: true }).click();
    const columns = page.getByTestId("kanban-card-move-to");
    await columns.getByRole("button", { name: row, exact: true }).click();
    await expect(columns).toBeHidden();
  }
  await expect(menu).toHaveCount(0);
}

/** What the card's header says its column is. */
const status = (detail: Locator) =>
  detail.locator('[data-slot="card-description"]');

test.describe("board card actions (live devserver)", () => {
  test("moves a card one column right, to a named column, and one left; the board follows", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const card = await seeded(page, "e2e-move", project);
    if (card === undefined)
      throw new Error(
        `no move card seeded for ${project}; the devserver runs without --seed-board`,
      );
    const detail = await openCard(page, card);
    await expect(status(detail)).toHaveText("In Backlog");

    // The one control: every change of state, and nothing else beside Back.
    await detail.getByRole("button", { name: "Card actions" }).click();
    const menu = page.getByTestId("kanban-card-actions-menu");
    await expect(
      menu.getByRole("menuitem", { name: "Move left" }),
    ).toBeDisabled();
    // Shown whole, never a region to scroll, on every viewport.
    await expect(menu).toBeInViewport({ ratio: 1 });
    expect(
      await menu.evaluate((el) => el.scrollHeight - el.clientHeight),
    ).toBeLessThanOrEqual(0);
    const scan = () =>
      new AxeBuilder({ page })
        .include('[role="menu"]')
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
        .analyze();
    let axe = await scan();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await page.screenshot({
      path: testInfo.outputPath(`board-card-actions-menu-${project}.png`),
    });
    await menu.getByRole("menuitem", { name: "Move to…", exact: true }).click();
    const columns = page.getByTestId("kanban-card-move-to");
    await expect(
      columns.getByRole("button", { name: "Backlog", exact: true }),
    ).toBeDisabled();
    await expect(
      columns.getByRole("button", { name: "Backlog", exact: true }),
    ).toHaveAttribute("aria-current", "true");
    await expect(columns).toBeInViewport({ ratio: 1 });
    await page.evaluate(() =>
      Promise.all(document.getAnimations().map((a) => a.finished)),
    );
    axe = await new AxeBuilder({ page })
      .include('[data-testid="kanban-card-move-to"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await page.screenshot({
      path: testInfo.outputPath(`board-card-actions-move-to-${project}.png`),
    });
    // Closing it moves nothing and returns to the control that asked.
    await page.keyboard.press("Escape");
    await expect(columns).toBeHidden();
    await expect(
      detail.getByRole("button", { name: "Card actions" }),
    ).toBeFocused();
    await expect(status(detail)).toHaveText("In Backlog");

    // While a move is on its way the control says so at the size it had: the
    // menu anchored to it is still closing, and a control that resized under
    // it, then back as the move landed, is a "ResizeObserver loop" page error.
    // The real move is held until the control is measured, then sent on.
    const control = detail.getByTestId("kanban-card-actions");
    const idle = await control.boundingBox();
    let release = () => {};
    const held = new Promise<void>((go) => {
      release = go;
    });
    await page.route(backendRoute("/card_move"), async (route) => {
      await held;
      await route.continue();
    });
    await pick(page, detail, "Move right to Ready");
    await expect(control).toHaveAccessibleName("Moving…");
    const busy = await control.boundingBox();
    release();
    await page.unrouteAll({ behavior: "wait" });
    expect(busy, "the control keeps its size while it works").toEqual(idle);
    await expect(control).toHaveAccessibleName("Card actions");
    await expect(status(detail)).toHaveText("In Ready");
    await expect(detail.getByTestId("kanban-answer-status")).toHaveText(
      "Moved to Ready.",
    );
    await expect
      .poll(async () => (await seeded(page, "e2e-move", project))?.column)
      .toBe("ready");

    await pick(page, detail, "Done");
    await expect(status(detail)).toHaveText("In Done");
    await pick(page, detail, "Move left to Skipped");
    await expect(status(detail)).toHaveText("In Skipped");
    await expect
      .poll(async () => (await seeded(page, "e2e-move", project))?.column)
      .toBe("skipped");
    await page.screenshot({
      path: testInfo.outputPath(`board-card-actions-moved-${project}.png`),
    });

    // Back on the board, the card stands in the column it was moved to.
    await detail.getByRole("button", { name: "Back to board" }).click();
    await expect(
      page.locator(`[data-column="skipped"] [data-board-card-id="${card.id}"]`),
    ).toBeVisible();
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  /**
   * The menu a phone's narrow card opens: a menu wider than the room beside
   * its button was pushed flush against the screen's edge, away from the
   * button that opened it. It keeps a margin from both edges and lines up
   * with one edge of its button. Opens the long card read-only: a card other
   * specs only read, so nothing here races their changes.
   */
  for (const width of [402, 375, 320]) {
    test(`at ${width} wide, the actions menu keeps off the screen's edges and lines up with its button`, async ({
      page,
    }, testInfo) => {
      test.skip(
        !testInfo.project.name.endsWith("375x667"),
        "sets its own phone size; one project per engine runs it",
      );
      const errors = collectBrowserErrors(page);
      const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
      expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
      const card = (
        (await res.json()) as { free_cards: FreeCard[] }
      ).free_cards.find((c) => c.id.endsWith("/e2e-long-mobile-375x667"));
      if (card === undefined)
        throw new Error("no long card seeded; run with --seed-board");
      await page.setViewportSize({ width, height: 667 });
      const detail = await openCard(page, card);
      const trigger = detail.getByTestId("kanban-card-actions");
      await trigger.click();
      const menu = page.getByTestId("kanban-card-actions-menu");
      await expect(menu).toBeVisible();
      await page.evaluate(() =>
        Promise.all(document.getAnimations().map((a) => a.finished)),
      );
      const at = await menu.boundingBox();
      const button = await trigger.boundingBox();
      if (at === null || button === null) throw new Error("not laid out");
      const where = JSON.stringify({ menu: at, button, width });
      await page.screenshot({
        path: testInfo.outputPath(
          `board-card-actions-edge-${width}-${testInfo.project.name}.png`,
        ),
      });
      expect(at.x, `left margin: ${where}`).toBeGreaterThanOrEqual(8 - 0.5);
      expect(at.x + at.width, `right margin: ${where}`).toBeLessThanOrEqual(
        width - 8 + 0.5,
      );
      expect(at.y, `under its button: ${where}`).toBeGreaterThanOrEqual(
        button.y + button.height,
      );
      const leftEdges = Math.abs(at.x - button.x);
      const rightEdges = Math.abs(at.x + at.width - (button.x + button.width));
      expect(
        Math.min(leftEdges, rightEdges),
        `lined up with one edge of its button: ${where}`,
      ).toBeLessThanOrEqual(1);
      await page.keyboard.press("Escape");
      await expect(menu).toHaveCount(0);
      expect(errors, errors.join("\n")).toHaveLength(0);
    });
  }

  test("archives a card only after asking, and says what it did", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const card = await seeded(page, "e2e-archive", project);
    if (card === undefined)
      throw new Error(
        `no archive card seeded for ${project}; the devserver runs without --seed-board`,
      );
    const detail = await openCard(page, card);

    await pick(page, detail, "Archive…");
    const ask = page.getByRole("alertdialog", {
      name: `Archive “${card.title}”?`,
    });
    await expect(ask).toContainText("Nothing on it is deleted.");
    const cancel = ask.getByRole("button", { name: "Cancel" });
    await expect(cancel).toBeFocused();
    await page.screenshot({
      path: testInfo.outputPath(
        `board-card-actions-archive-ask-${project}.png`,
      ),
    });
    await cancel.click();
    await expect(ask).toBeHidden();
    expect(
      await seeded(page, "e2e-archive", project),
      "Cancel archives nothing",
    ).toEqual(card);

    await pick(page, detail, "Archive…");
    await ask.getByRole("button", { name: "Archive card" }).click();
    await expect(detail).toBeHidden();
    const notice = page.getByTestId("kanban-notice");
    await expect(notice).toHaveText(`Archived “${card.title}”.`);
    await expect(notice).toBeFocused();
    await expect(page.locator(`[data-board-card-id="${card.id}"]`)).toHaveCount(
      0,
    );
    expect(
      await seeded(page, "e2e-archive", project),
      "off the backend's board",
    ).toBeUndefined();
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
