import { expect, type Locator } from "@playwright/test";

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
