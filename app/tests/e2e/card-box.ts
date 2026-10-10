import { expect, type Locator, type Page } from "@playwright/test";

/**
 * Where an open card's actions are pressed from: below a 40rem card bar (a
 * phone, the board in a sidebar) one "Actions" button opening Move, Archive…
 * and Delete…; wider, "Move" by name, its menu holding the moves, beside
 * Archive… and Delete….
 *
 * @param detail the open card (`kanban-card-detail`)
 */
export async function cardActionsTrigger(
  detail: Locator,
): Promise<{ trigger: Locator; narrow: boolean }> {
  // By test id, not name: Move says "Moving…" while it works.
  const actions = detail.getByTestId("kanban-card-actions-open");
  const move = detail.getByTestId("kanban-card-move");
  // Both are drawn; the bar's width shows one.
  await expect(actions.or(move).filter({ visible: true })).toHaveCount(1);
  const narrow = await actions.isVisible();
  return { trigger: narrow ? actions : move, narrow };
}

/**
 * Does `row` among an open card's actions as a person does: "Archive…" and
 * "Delete…" are buttons of their own on a wide bar and rows of the Actions
 * menu on a narrow one; a move ("Move right to Done", "Move left") is a row
 * of the menu; anything else is a column, in the window "Move to…" opens.
 */
export async function pickCardAction(
  page: Page,
  detail: Locator,
  row: string,
): Promise<void> {
  const { trigger, narrow } = await cardActionsTrigger(detail);
  if (!narrow && (row === "Archive…" || row === "Delete…")) {
    await detail
      .getByTestId("kanban-card-bar")
      .getByRole("button", { name: row, exact: true })
      .click();
    return;
  }
  await trigger.click();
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

/**
 * Opens an open card's pinned reply or comment box as the person does, by
 * its label line: a card opens with it folded (DL-605 item 3). Does nothing
 * to a box already open.
 *
 * @param card the open card (`kanban-card-detail`)
 */
export async function openPinnedBox(card: Locator): Promise<void> {
  const press = card.getByTestId("composer-fold");
  await expect(press).toBeVisible();
  // On its words, at the bar's start, where a person reads it: on a narrow
  // card the box's own switches can fill the bar's middle.
  const bar = await press.boundingBox();
  if ((await press.getAttribute("aria-expanded")) === "false")
    await press.click({
      position: { x: 16, y: Math.max(1, (bar?.height ?? 2) / 2) },
    });
  await expect(press).toHaveAttribute("aria-expanded", "true");
}

/**
 * Opens an open card's header as the person does, by a press on its title:
 * a card opens with it folded (DL-605 item 3). Does nothing to one open.
 */
export async function openCardHeader(card: Locator): Promise<void> {
  const title = card.getByTestId("kanban-card-head-toggle");
  if ((await title.getAttribute("aria-expanded")) === "false")
    await title.click();
  await expect(title).toHaveAttribute("aria-expanded", "true");
}
