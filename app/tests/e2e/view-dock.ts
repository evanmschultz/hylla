import { expect, type Locator, type Page } from "@playwright/test";

/**
 * Presses a main-area view's Minimize or To sidebar as a person does: from
 * the view's "⋯" list, where a narrow view keeps both, else by the view's
 * own button (`ViewActions.tsx`). The list is looked in first: a view's
 * width, and so where the button is, can still be settling.
 *
 * @param view the view (`[data-main-view=…]`)
 * @param name the view's name as its buttons say it, "board"
 */
export async function pressViewAction(
  page: Page,
  view: Locator,
  name: string,
  action: "Minimize" | "To sidebar",
): Promise<void> {
  await view.getByRole("button", { name: `More for ${name}` }).click();
  const menu = page.getByRole("menu", { name: `More for ${name}` });
  await expect(menu).toBeVisible();
  const row = menu.getByRole("menuitem", { name: action, exact: true });
  if ((await row.count()) > 0) {
    await row.click();
    return;
  }
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();
  const own =
    action === "Minimize" ? `Minimize ${name}` : `Move ${name} to sidebar`;
  await view.getByRole("button", { name: own }).click();
}

/** Moves a main-area view back to its sidebar ({@link pressViewAction}). */
export function moveViewToSidebar(
  page: Page,
  view: Locator,
  name: string,
): Promise<void> {
  return pressViewAction(page, view, name, "To sidebar");
}
