import type { Locator, Page } from "@playwright/test";

/**
 * A press where `what` is drawn, by the mouse at that point, as a person's
 * lands: whatever is drawn on top there takes it, and nothing is waited for.
 * A fold's words fold it whichever element takes the press (DL-564), and this
 * is the press that shows it.
 */
export async function pressOn(page: Page, what: Locator): Promise<void> {
  await what.scrollIntoViewIfNeeded();
  const box = await what.boundingBox();
  if (box === null) throw new Error("pressOn: nothing drawn to press");
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
}
