import { expect, type Locator, type Page } from "@playwright/test";

/**
 * Where an open card's actions are pressed from: ONE "⋯" at the right of the
 * card's bar, on every size (DL-610 item 1), opening the moves, Archive… and
 * Delete….
 *
 * @param detail the open card (`kanban-card-detail`)
 */
export async function cardActionsTrigger(detail: Locator): Promise<Locator> {
  const more = detail
    .getByTestId("kanban-card-bar")
    .getByRole("button", { name: "Card actions", exact: true });
  await expect(more).toBeVisible();
  return more;
}

/**
 * Does `row` among an open card's actions as a person does: a row of the ⋯'s
 * list ("Archive…", "Delete…", "Move right to Done", "Move left"); anything
 * else is a column, in the window "Move to…" opens.
 */
export async function pickCardAction(
  page: Page,
  detail: Locator,
  row: string,
): Promise<void> {
  const trigger = await cardActionsTrigger(detail);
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

export interface RecipientWordsSight {
  text: string;
  fragments: number;
  lines: number;
  whole: boolean;
  ellipsis: boolean;
}

/** Text ranges see wrapped glyphs, unlike an element's uncut border box. */
export async function recipientWordsSight(
  button: Locator,
): Promise<RecipientWordsSight> {
  return button.evaluate((el) => {
    const words = el.querySelector<HTMLElement>("[data-composer-to-words]");
    const card = el.closest('[data-testid="kanban-card-detail"]');
    if (words === null || card === null)
      throw new Error("recipient words or card is missing");
    const range = document.createRange();
    range.selectNodeContents(words);
    const fragments = [...range.getClientRects()].filter((r) => r.width > 0);
    const bounds = [el, card].map((node) => node.getBoundingClientRect());
    const inside = (r: DOMRect) =>
      r.left >= -0.5 &&
      r.right <= window.innerWidth + 0.5 &&
      r.top >= -0.5 &&
      r.bottom <= window.innerHeight + 0.5 &&
      bounds.every(
        (b) =>
          r.left >= b.left - 0.5 &&
          r.right <= b.right + 0.5 &&
          r.top >= b.top - 0.5 &&
          r.bottom <= b.bottom + 0.5,
      ) &&
      el.contains(
        document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2),
      );
    const ancestors: Element[] = [];
    for (
      let node: Element | null = words;
      node !== null;
      node = node.parentElement
    ) {
      ancestors.push(node);
      if (node === card) break;
    }
    return {
      text: words.textContent ?? "",
      fragments: fragments.length,
      lines: new Set(fragments.map((r) => Math.round(r.top))).size,
      whole: fragments.length > 0 && fragments.every(inside),
      ellipsis: ancestors.some(
        (node) => getComputedStyle(node).textOverflow === "ellipsis",
      ),
    };
  });
}

/** Opens a folded card header by its title; leaves an open header alone. */
export async function openCardHeader(card: Locator): Promise<void> {
  const title = card.getByTestId("kanban-card-head-toggle");
  if ((await title.getAttribute("aria-expanded")) === "false")
    await title.click();
  await expect(title).toHaveAttribute("aria-expanded", "true");
}
