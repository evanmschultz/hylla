import { expect, type Locator, type Page, test } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import { BACKEND_URL, backendRoute } from "./backend";
import { openCardHeader } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";

/**
 * A board card moved and archived from its actions, each named at the right
 * of the card's one bar (DL-605 item 2, DL-432, DL-414 item 4) against the
 * LIVE devserver. The phone app renders this same screen, so every viewport
 * runs it, WebKit's too.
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

/**
 * This project's seeded card, without its place in the column: every
 * project's seeded cards share Backlog, so the place moves while this card
 * does not.
 */
async function seeded(
  page: Page,
  key: string,
  project: string,
): Promise<FreeCard | undefined> {
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  const card = (
    (await res.json()) as { free_cards: FreeCard[] }
  ).free_cards.find((c) => c.id.endsWith(`/${key}-${project}`));
  if (card === undefined) return undefined;
  const { position: _place, ...rest } = card as FreeCard & {
    position?: unknown;
  };
  return rest;
}

async function openCard(page: Page, card: FreeCard): Promise<Locator> {
  await page.goto(KANBAN_URL);
  const button = page.locator(`[data-board-card-id="${card.id}"]`);
  await expect(button).toBeVisible({ timeout: 30_000 });
  await button.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toBeVisible();
  // Opened, the header says where the card is, and below iPad width it holds
  // the actions (DL-607).
  await openCardHeader(detail);
  return detail;
}

/**
 * Does `row` among the card's named actions: "Archive…" is a button of its
 * own; a move is a row of the Move menu, or a column, in the window "Move
 * to…" opens.
 */
async function pick(page: Page, detail: Locator, row: string): Promise<void> {
  if (row === "Archive…") {
    await detail.getByRole("button", { name: row, exact: true }).click();
    return;
  }
  await detail.getByRole("button", { name: "Move", exact: true }).click();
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

    // Move: every column it can go to.
    const move = detail.getByRole("button", { name: "Move", exact: true });
    await move.click();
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
    await expect(move).toBeFocused();
    await expect(status(detail)).toHaveText("In Backlog");

    // While a move is on its way Move says so at the size it had: the menu
    // anchored to it is still closing, and a button that resized under it,
    // then back as the move landed, is a "ResizeObserver loop" page error.
    // The real move is held until the button is measured, then sent on.
    const control = detail.getByTestId("kanban-card-move");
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
    expect(busy, "the button keeps its size while it works").toEqual(idle);
    await expect(control).toHaveAccessibleName("Move");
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
    await detail.getByTestId("kanban-card-back").click();
    await expect(
      page.locator(`[data-column="skipped"] [data-board-card-id="${card.id}"]`),
    ).toBeVisible();
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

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
