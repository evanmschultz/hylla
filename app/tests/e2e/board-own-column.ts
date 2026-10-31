import { expect, type Page, type TestInfo } from "@playwright/test";

/**
 * A name no other test running now holds: the time alone is not one, since
 * two workers may start the same test in the same millisecond, and a column
 * named twice is refused. A worker runs one test at a time.
 */
export function ownStamp(testInfo: TestInfo): string {
  return `${testInfo.project.name}-w${testInfo.workerIndex}-${Date.now().toString(36)}`;
}

/**
 * Shows only `column` on the board, through the board's own Column filter.
 *
 * The board is shared by every spec running beside this one, and each adds
 * and removes columns of its own: shown, they shift the strip sideways under
 * a drag or a held key, and a card lands in a column another spec added.
 * With one column on screen, nothing another spec does moves what this one
 * presses.
 */
export async function showOnlyColumn(
  page: Page,
  column: string,
): Promise<void> {
  const open = page.getByTestId("kanban-search-open");
  await expect(open).toBeVisible({ timeout: 30_000 });
  await open.click();
  await expect(page.getByTestId("kanban-finder")).toBeVisible();
  const toggle = page.getByTestId("kanban-filters-toggle");
  if ((await toggle.getAttribute("aria-expanded")) === "false")
    await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  await page.getByTestId("kanban-filter-column").click();
  await page.getByRole("option", { name: column, exact: true }).click();
  await page.keyboard.press("Escape");
  await expect(
    page.getByRole("dialog", { name: "Sort and filter" }),
  ).toBeHidden();
  await expect(toggle).toBeFocused();
  await expect(page.locator("section[data-column]")).toHaveCount(1);
  await expect(page.locator(`section[data-column="${column}"]`)).toBeVisible();
}
