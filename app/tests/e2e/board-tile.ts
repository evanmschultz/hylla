import type { Locator, Page } from "@playwright/test";
import { expect } from "./protocol-capture";

/**
 * The most scrolls, over every column searched, before what is sought must be
 * there: each scroll draws at least a page more of a column.
 */
const MOST_SCROLLS = 60;

/** What a column draws as a tile: a board card or a run's step. */
const TILE = "[data-board-card-id], [data-step-key]";

/** How long the board's first read may take, as callers waited for it before. */
const FIRST_READ = 30_000;

/** The column one scroll moved: its name, the count it shows, and tiles drawn. */
interface Scrolled {
  column: string;
  holds: string;
  drawn: number;
}

/**
 * The element a search runs in: the page's whole body, or the one board a
 * caller names, as the app's sidebar board.
 */
function rootOf(scope: Page | Locator): Locator {
  return "goto" in scope ? scope.locator("body") : scope;
}

function sectionSelector(column: string | undefined): string {
  return column === undefined
    ? "section[data-column]"
    : `section[data-column="${column}"]`;
}

/**
 * Scrolls down, as a person does, until `found` holds: the column `column`,
 * or, unnamed, the first column the board cut short. A column draws only the
 * tiles near what the reader sees (card speed-1-window-the-board-2026-11-12),
 * and the e2e board is shared, so a tile far down a long column is in the page
 * only once the column is scrolled to it. A scroll brings the column's last
 * drawn tile into view on both axes, so on a phone, where one column shows at
 * a time, the strip turns to that column too.
 *
 * Once no column searched is cut, every tile is drawn, and `found` is waited
 * for as it was before: a card may still be on its way in a board read. Fails
 * naming the column, the count it shows and how many tiles it drew.
 */
async function scrollUntil(
  scope: Page | Locator,
  column: string | undefined,
  found: () => Promise<boolean>,
  sought: string,
  firstRead: number,
): Promise<void> {
  if (await found()) return;
  const root = rootOf(scope);
  await expect(
    root.locator(sectionSelector(column)).first(),
    column === undefined ? "the board drew no column" : `no column ${column}`,
  ).toBeAttached({ timeout: firstRead });
  for (let scroll = 0; !(await found()); scroll += 1) {
    // Other tests write the shared board, which can redraw a tile at any
    // time. Finding the last tile and scrolling to it in one page task means
    // no redraw can come between the two.
    const at = await root.evaluate(
      (el, { selector, tile }): Scrolled | null => {
        for (const section of el.querySelectorAll<HTMLElement>(selector)) {
          if (section.querySelector("[data-window-room]") === null) continue;
          const name = section.dataset.column ?? "";
          const tiles = section.querySelectorAll(tile);
          tiles[tiles.length - 1]?.scrollIntoView({
            block: "end",
            inline: "nearest",
          });
          const count = section.querySelector(
            `[data-testid="kanban-count-${name}"]`,
          );
          return {
            column: name,
            holds: count?.textContent?.trim() ?? "an unknown count of",
            drawn: tiles.length,
          };
        }
        return null;
      },
      { selector: sectionSelector(column), tile: TILE },
    );
    if (at === null) {
      await expect
        .poll(found, {
          message: `${sought} not on the board: ${column === undefined ? "every column" : `column ${column}`} is drawn whole`,
          timeout: firstRead,
        })
        .toBe(true);
      return;
    }
    if (scroll === MOST_SCROLLS)
      throw new Error(
        `${sought} not reached after ${scroll} scrolls: column ${at.column} holds ${at.holds} tiles and drew ${at.drawn}`,
      );
    const tiles = root.locator(`${sectionSelector(at.column)} :is(${TILE})`);
    await expect
      .poll(async () => (await found()) || (await tiles.count()) > at.drawn, {
        message: `${sought}: column ${at.column} holds ${at.holds} tiles; scrolled to its drawn end, it stayed at ${at.drawn}`,
      })
      .toBe(true);
  }
}

/**
 * The opener of board card `id`, reached as a person reaches it: by scrolling
 * its column down until the board draws its tile. `column` names the column
 * when the caller knows it; without it, each column the board cut short is
 * scrolled in turn. `scope` is the page, or the board to search in. A tile
 * already drawn is returned at once, and nothing scrolls.
 *
 * `firstRead` bounds the wait for the board's first read, and for a card
 * still on its way once every column is drawn whole.
 */
export async function boardTile(
  scope: Page | Locator,
  id: string,
  {
    column,
    firstRead = FIRST_READ,
  }: { column?: string; firstRead?: number } = {},
): Promise<Locator> {
  const opener = scope.locator(
    `${column === undefined ? "" : `${sectionSelector(column)} `}[data-board-card-id="${id}"]`,
  );
  await scrollUntil(
    scope,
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
  const section = page.locator(sectionSelector(column));
  await expect(section, `no column ${column}`).toBeAttached();
  const room = section.locator("[data-window-room]");
  await scrollUntil(
    page,
    column,
    async () => (await room.count()) === 0,
    "its end",
    FIRST_READ,
  );
}
