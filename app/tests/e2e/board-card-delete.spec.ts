import { AxeBuilder } from "./a11y-scan";
import { BACKEND_URL, backendRoute } from "./backend";
import { ownCard } from "./board-own-card";
import { boardTile } from "./board-tile";
import { cardActionsTrigger, openCardHeader } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import { pressTab } from "./focus-tab";
import {
  expect,
  type Locator,
  type Page,
  type TestInfo,
  test,
} from "./protocol-capture";

/**
 * A board card deleted from its panel against the LIVE devserver. The phone
 * app renders this same screen, so every viewport runs it.
 *
 * Each test makes its own card in Backlog, with no thread: a card deleted
 * once is not there for a repeat or a retry to delete.
 */

const KANBAN_URL = "/kanban.html";

interface FreeCard {
  id: string;
  title: string;
  column: string;
}

async function boardCards(page: Page): Promise<FreeCard[]> {
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  return ((await res.json()) as { free_cards: FreeCard[] }).free_cards;
}

/** A card of this test's own to delete, read back from the devserver. */
async function mint(page: Page, info: TestInfo): Promise<FreeCard> {
  const { id } = ownCard(info, "delete", {
    column: "backlog",
    title: "Old spike",
    body: "A spike that is no longer needed.",
  });
  const card = await deleteTarget(page, id);
  if (card === undefined) throw new Error(`card ${id} is not on the board`);
  return card;
}

/**
 * The card to delete; `undefined` once it is gone. Its place in the column
 * is left out: other specs' cards share Backlog, so the place moves while
 * this card does not.
 */
async function deleteTarget(
  page: Page,
  id: string,
): Promise<FreeCard | undefined> {
  const card = (await boardCards(page)).find((c) => c.id === id);
  if (card === undefined) return undefined;
  const { position: _place, ...rest } = card as FreeCard & {
    position?: unknown;
  };
  return rest;
}

async function openPanel(page: Page, card: FreeCard) {
  await page.goto(KANBAN_URL);
  const button = await boardTile(page, card.id, { column: card.column });
  await expect(button).toBeVisible({ timeout: 30_000 });
  await expect(button).toHaveAccessibleName(`Open ${card.title}`);
  await button.focus();
  await page.keyboard.press("Enter");
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toBeVisible();
  await openCardHeader(detail);
  // Delete only in the card's one bar, named, never in its body.
  await expect(
    detail.getByTestId("kanban-card-body").getByRole("button", {
      name: /delete/i,
    }),
  ).toHaveCount(0);
  return { button, detail };
}

/**
 * Asks to delete by keyboard, as a person without a pointer would: from the
 * last row of the list the card's one ⋯ opens (DL-610 item 1).
 *
 * @returns the control that asked, where focus goes back to
 */
async function askToDelete(page: Page, detail: Locator) {
  const trigger = await cardActionsTrigger(detail);
  await trigger.focus();
  await page.keyboard.press("Enter");
  const row = page.getByRole("menu").getByRole("menuitem", { name: "Delete…" });
  await expect(row).toBeVisible();
  await page.keyboard.press("End");
  await expect(row).toBeFocused();
  await page.keyboard.press("Enter");
  return trigger;
}

test.describe("board card delete (live devserver)", () => {
  test("a refused delete shows the server's reason and keeps the card", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const card = await mint(page, testInfo);
    const { detail } = await openPanel(page, card);

    // The REAL server refuses: the request is re-aimed at a card that does
    // not exist, so the reason shown is the devserver's own bytes.
    await page.route(backendRoute("/card_delete"), async (route) => {
      await route.continue({
        postData: JSON.stringify({
          card_id: "hylla.work@main/card/e2e-no-such-card",
          card_version: "",
          thread: [],
        }),
      });
    });
    await askToDelete(page, detail);
    const ask = page.getByRole("alertdialog", {
      name: `Delete “${card.title}”?`,
    });
    await ask.getByRole("button", { name: "Delete card" }).click();

    const alert = detail.getByRole("alert");
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(alert).toContainText("Delete refused");
    await expect(alert).toContainText("e2e-no-such-card");
    await expect(alert).not.toContainText("/card_delete");
    await page.screenshot({
      path: testInfo.outputPath(`board-card-delete-refused-${project}.png`),
    });
    await page.unrouteAll({ behavior: "ignoreErrors" });
    expect(await deleteTarget(page, card.id), "the card survives").toEqual(
      card,
    );
  });

  test("asks first, deletes on confirm, and says what it did", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const card = await mint(page, testInfo);
    const { detail } = await openPanel(page, card);

    await cardActionsTrigger(detail);
    await page.screenshot({
      path: testInfo.outputPath(`board-card-delete-panel-${project}.png`),
    });

    // Cancel first: nothing changes.
    const actions = await askToDelete(page, detail);
    const ask = page.getByRole("alertdialog", {
      name: `Delete “${card.title}”?`,
    });
    await expect(ask).toBeVisible();
    await expect(ask).toContainText("This can't be undone.");
    // An empty card still says what a delete takes, in words, then the count.
    await expect(ask).toContainText(
      "Its questions, replies, comments and outcomes go with it.",
    );
    await expect(ask).toContainText("On it now: none of these.");
    const cancel = ask.getByRole("button", { name: "Cancel" });
    // The safe choice holds focus, so Enter alone never deletes.
    await expect(cancel).toBeFocused();
    // Stacked, as on a phone, Cancel is the lower button, nearest the thumb,
    // with room between the two so a short reach does not land on Delete.
    // Polled: the dialog grows to its size as it opens.
    const confirm = ask.getByRole("button", { name: "Delete card" });
    const viewport = page.viewportSize();
    if (viewport !== null && viewport.width < 640) {
      await expect
        .poll(async () => {
          const c = await cancel.boundingBox();
          const d = await confirm.boundingBox();
          return c === null || d === null ? -1 : c.y - (d.y + d.height);
        })
        .toBeGreaterThanOrEqual(15);
    }
    expect(
      Number(await cancel.evaluate((el) => getComputedStyle(el).fontWeight)),
      "Cancel is the heavier of the two",
    ).toBeGreaterThan(
      Number(await confirm.evaluate((el) => getComputedStyle(el).fontWeight)),
    );
    const axe = await new AxeBuilder({ page })
      .include('[role="alertdialog"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await page.screenshot({
      path: testInfo.outputPath(`board-card-delete-ask-${project}.png`),
    });
    await page.keyboard.press("Enter");
    await expect(ask).toBeHidden();
    // Back where the person was: the control that asked.
    await expect(actions).toBeFocused();
    expect(await deleteTarget(page, card.id), "Cancel deletes nothing").toEqual(
      card,
    );

    // Now for real, by keyboard: Tab from Cancel to Delete.
    await askToDelete(page, detail);
    await expect(ask).toBeVisible();
    await expect(cancel).toBeFocused();
    await pressTab(page);
    await expect(
      ask.getByRole("button", { name: "Delete card" }),
    ).toBeFocused();
    await page.keyboard.press("Enter");

    await expect(detail).toBeHidden();
    const notice = page.getByTestId("kanban-notice");
    await expect(notice).toHaveText(`Deleted “${card.title}”.`);
    await expect(notice).toBeFocused();
    await expect(page.locator(`[data-board-card-id="${card.id}"]`)).toHaveCount(
      0,
    );
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(
      await deleteTarget(page, card.id),
      "gone from the backend's board",
    ).toBeUndefined();
    await page.screenshot({
      path: testInfo.outputPath(`board-card-delete-done-${project}.png`),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
