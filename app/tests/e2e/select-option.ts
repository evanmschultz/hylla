import { expect, type Locator, type Page } from "@playwright/test";

/**
 * PICKING AN OPTION BY POINTER, once the open list has stopped moving.
 *
 * A list too tall for its window draws a scroll button. Scrolling it makes the
 * list grow, then drop the button, and dropping it moves every option by the
 * button's height a few milliseconds after the scroll. `click()` scrolls and
 * presses in one step, so on a busy machine that move lands inside the click:
 * the press reaches the neighbouring option, or the press and the release reach
 * two different options and nothing is picked. The list then stays open, and an
 * open list takes every click on the page behind it.
 */

/**
 * True when each scroll button is drawn exactly when the list can still scroll
 * that way. A button about to appear or go is the one thing that moves an
 * option after a scroll, so this is the list at rest. The two tests are the
 * select's own, read from the same element.
 */
function listAtRest(list: Element): boolean {
  const viewport = list.querySelector("[data-radix-select-viewport]");
  if (viewport === null) throw new Error("the open list has no scroll area");
  const draws = (way: "up" | "down") =>
    list.querySelector(`[data-slot="select-scroll-${way}-button"]`) !== null;
  const canScrollUp = viewport.scrollTop > 0;
  const canScrollDown =
    Math.ceil(viewport.scrollTop) <
    viewport.scrollHeight - viewport.clientHeight;
  return draws("up") === canScrollUp && draws("down") === canScrollDown;
}

/** The open list that holds `option`. */
function listOf(page: Page, option: Locator): Locator {
  return page.getByRole("listbox").filter({ has: option });
}

/**
 * Picks the option named exactly `name` from the open select, and returns once
 * the list is gone and the page takes clicks again.
 *
 * `heldMs` keeps the button down that long before the release, which is how a
 * test leaves the list time to move between the two.
 */
export async function pickOption(
  page: Page,
  name: string,
  heldMs = 0,
): Promise<void> {
  const option = page.getByRole("option", { name, exact: true });
  const list = listOf(page, option);
  // Scrolled again on every read: a scroll that changed nothing is what leaves
  // the click below with no scroll of its own to make.
  await expect
    .poll(
      async () => {
        await option.scrollIntoViewIfNeeded();
        return list.evaluate(listAtRest);
      },
      { message: `the list holding “${name}” never came to rest` },
    )
    .toBe(true);
  await option.click({ delay: heldMs });
  // A missed pick fails here, by name, not at the next click on the page.
  await expect(
    list,
    `“${name}” was clicked and the list stayed open`,
  ).toHaveCount(0);
  await expect(page.locator("body")).not.toHaveCSS("pointer-events", "none");
}
