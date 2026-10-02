import { expect, type Locator, type Page } from "@playwright/test";

/**
 * Below this viewport width the header has no room for the palette button and
 * offers the palette under More instead. Every project sits well clear of it
 * (375 below; 768 and 1280 above), and `paletteMenu` checks the header agrees,
 * so a tier moving past a project fails here rather than as a missing button.
 */
const PHONE_WIDTH = 480;

/**
 * The More menu, opened, when this window keeps the palette there; `null` when
 * the palette button sits in the header row.
 *
 * Decided by the viewport, not by what is on screen: the header starts in its
 * full tier and settles after its first measure, so the button can be drawn
 * for a moment at phone width and gone by the time it is clicked.
 */
export async function paletteMenu(page: Page): Promise<Locator | null> {
  const header = page.locator("[data-room]");
  const button = page.getByRole("button", { name: "Command palette" });
  const width = page.viewportSize()?.width;
  if (width === undefined) throw new Error("the page has no viewport size");
  if (width >= PHONE_WIDTH) {
    await expect(header).toHaveAttribute("data-room", "full");
    await expect(button).toBeVisible();
    return null;
  }
  // Retried: this waits out the header's first measure.
  await expect(header).not.toHaveAttribute("data-room", "full");
  await expect(button).toHaveCount(0);
  await page.getByRole("button", { name: "More", exact: true }).click();
  const menu = page.getByRole("menu");
  await expect(menu).toBeVisible();
  return menu;
}

/** Opens the palette the way a person does at this window's width. */
export async function openCommandPalette(page: Page): Promise<void> {
  const menu = await paletteMenu(page);
  if (menu === null) {
    await page.getByRole("button", { name: "Command palette" }).click();
    return;
  }
  await menu.getByRole("menuitem", { name: /Command palette/ }).click();
}
