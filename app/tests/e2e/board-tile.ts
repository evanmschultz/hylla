import type { Locator, Page } from "@playwright/test";
import { expect } from "./protocol-capture";

/**
 * The most times a column is scrolled to its drawn end before what is sought
 * must be there: each scroll draws at least a page more of the column.
 */
const MOST_SCROLLS = 40;

/**
 * Scrolls column `column` down, as a person does, until `found` holds. A
 * column draws only the cards near what the reader sees (card
 * speed-1-window-the-board-2026-11-12), and the e2e board is shared, so a
 * card far down a long column is in the page only once the column is
 * scrolled to it. Fails, naming the column and how many tiles it drew, when
 * the column stops growing first.
 *
 * `firstRead` bounds the wait for the board's first read.
 */
async function scrollColumn(
  page: Page,
  column: string,
  found: () => Promise<boolean>,
  sought: string,
  firstRead?: number,
): Promise<void> {
  const tileSelector = `section[data-column="${column}"] [data-board-card-id]`;
  const tiles = page.locator(tileSelector);
  if (await found()) return;
  await expect(tiles.first(), `column ${column} drew no card`).toBeAttached(
    firstRead === undefined ? {} : { timeout: firstRead },
  );
  for (let scroll = 0; !(await found()); scroll += 1) {
    const drawn = await tiles.count();
    if (scroll === MOST_SCROLLS)
      throw new Error(
        `${sought} not in column ${column} after ${scroll} scrolls; it drew ${drawn} tiles`,
      );
    // Other tests write the shared board, which can redraw a tile at any
    // time. Finding the last tile and scrolling to it in one page task means
    // no redraw can come between the two.
    await page.evaluate((selector) => {
      const drawnTiles = document.querySelectorAll(selector);
      drawnTiles[drawnTiles.length - 1]?.scrollIntoView({
        block: "end",
        inline: "nearest",
      });
    }, tileSelector);
    await expect
      .poll(async () => (await found()) || (await tiles.count()) > drawn, {
        message: `${sought} not in column ${column}: scrolled to its end, it stayed at ${drawn} tiles`,
      })
      .toBe(true);
  }
}

/**
 * The opener of board card `id` in column `column`, reached as a person
 * reaches it: by scrolling the column down until the board draws its tile.
 * `firstRead` bounds the wait for the board's first read, as callers waited
 * for the card itself before.
 */
export async function boardCardInReach(
  page: Page,
  column: string,
  id: string,
  firstRead?: number,
): Promise<Locator> {
  const opener = page.locator(
    `section[data-column="${column}"] [data-board-card-id="${id}"]`,
  );
  await scrollColumn(
    page,
    column,
    async () => (await opener.count()) > 0,
    `card ${id}`,
    firstRead,
  );
  return opener;
}

/**
 * Scrolls column `column` to its true end, so every tile it holds is drawn:
 * a cut column ends in its room (`data-window-room`), a whole one does not.
 */
export async function wholeColumnDrawn(
  page: Page,
  column: string,
): Promise<void> {
  const section = page.locator(`section[data-column="${column}"]`);
  await expect(section, `no column ${column}`).toBeAttached();
  const room = section.locator("[data-window-room]");
  await scrollColumn(
    page,
    column,
    async () => (await room.count()) === 0,
    "its end",
  );
}
