import { expect, type Page, test } from "@playwright/test";
import { assertClean, scanWithTargets } from "./a11y-scan";
import { BACKEND_URL } from "./backend";
import { collectBrowserErrors } from "./console-collectors";

/**
 * Sorting and filtering the board against the LIVE devserver (HYLLA.md §9).
 * The phone app renders this same screen, so every viewport project runs it.
 *
 * The oracle is the board read itself: every card carries the write that made
 * it (`created_seq`), which never changes, and the one that last put it on
 * top (`topped_seq`), which only an escalation moves, so the order on screen
 * is checked against them even while other specs answer, attach to or delete
 * seeded cards.
 * Only cards present in both reads are compared, for the same reason.
 */

const KANBAN_URL = "/kanban.html";

interface Card {
  id: string;
  title: string;
  column: string;
  created_seq: number;
  topped_seq: number;
  updated_seq: number;
  attachments?: unknown[];
}

/** "Newest first": the card put on top last, then the newer. */
const newest = (a: Card, b: Card): number =>
  b.topped_seq - a.topped_seq || b.created_seq - a.created_seq;

async function readBoard(page: Page): Promise<Card[]> {
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  return ((await res.json()) as { free_cards: Card[] }).free_cards;
}

/** Board-card ids per column, top to bottom, as the screen shows them. */
async function shownByColumn(page: Page): Promise<Map<string, string[]>> {
  const pairs = await page
    .locator("[data-column] [data-board-card-id]")
    .evaluateAll((cards) =>
      cards.map((c) => [
        c.closest("[data-column]")?.getAttribute("data-column") ?? "",
        c.getAttribute("data-board-card-id") ?? "",
      ]),
    );
  const out = new Map<string, string[]>();
  for (const [column, id] of pairs)
    out.set(column, [...(out.get(column) ?? []), id]);
  return out;
}

/** Every column holds its cards in `cmp` order, by the board read's fields. */
async function expectOrder(
  page: Page,
  cmp: (a: Card, b: Card) => number,
  label: string,
): Promise<void> {
  const shown = await shownByColumn(page);
  const byId = new Map((await readBoard(page)).map((c) => [c.id, c]));
  let compared = 0;
  for (const [column, ids] of shown) {
    const known = ids.flatMap((id) => byId.get(id) ?? []);
    expect(
      known.map((c) => c.id),
      `${label}: ${column}`,
    ).toEqual([...known].sort(cmp).map((c) => c.id));
    compared += known.length;
  }
  expect(compared, `${label}: cards compared`).toBeGreaterThan(1);
}

/**
 * The board's search sits folded behind a magnifier in its header row and
 * opens in that row (DL-557, DL-578 item 1).
 */
async function openFinder(page: Page): Promise<void> {
  const open = page.getByTestId("kanban-search-open");
  await expect(open).toBeVisible({ timeout: 30_000 });
  await open.click();
  await expect(page.getByTestId("kanban-finder")).toBeVisible();
}

async function pickSort(page: Page, name: string): Promise<void> {
  await page.getByTestId("kanban-sort").click();
  await page.getByRole("option", { name, exact: true }).click();
  await expect(page.getByTestId("kanban-sort")).toHaveText(`Sort: ${name}`);
}

test.describe("board sort and filter (live devserver)", () => {
  test("orders every column newest first, re-sorts, searches, filters and clears", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    await page.goto(KANBAN_URL);
    await openFinder(page);
    await expect(page.locator("[data-board-card-id]").first()).toBeVisible();

    // Default: newest first, said as what the control does.
    await expect(page.getByTestId("kanban-sort")).toHaveText(
      "Sort: Newest first",
    );
    await expect(
      page.getByRole("combobox", { name: "Sort:", exact: true }),
    ).toBeVisible();
    await expectOrder(page, newest, "newest");
    await page.screenshot({
      path: testInfo.outputPath(`board-sort-newest-${project}.png`),
    });

    await pickSort(page, "Oldest first");
    await expectOrder(page, (a, b) => a.created_seq - b.created_seq, "oldest");
    await pickSort(page, "Title A–Z");
    await expectOrder(
      page,
      (a, b) =>
        a.title.localeCompare(b.title, undefined, {
          sensitivity: "base",
          numeric: true,
        }) || newest(a, b),
      "title",
    );
    await pickSort(page, "Newest first");

    // Search: every card left names the words; the count says how many.
    const search = page.getByRole("searchbox", { name: "Search cards" });
    await search.fill("linked files");
    const titles = page.locator("[data-column] [data-board-card-id]");
    await expect(titles.first()).toBeVisible();
    for (const label of await titles.evaluateAll((b) =>
      b.map((e) => e.getAttribute("aria-label") ?? ""),
    ))
      expect(label.toLowerCase()).toContain("linked files");
    const shown = page.getByTestId("kanban-shown");
    const n = await titles.count();
    await expect(shown).toHaveText(new RegExp(`^${n} of \\d+ cards$`));

    // A filter, reached and pressed from the keyboard. Named "Filters" with
    // none on, and with how many are on once one is.
    const toggle = page.getByTestId("kanban-filters-toggle");
    await expect(toggle).toHaveAccessibleName("Filters");
    await toggle.focus();
    await page.keyboard.press("Enter");
    await expect(toggle).toHaveAttribute("aria-expanded", "true");
    const waiting = page
      .getByRole("group", { name: "Filters" })
      .getByRole("button", { name: "Waiting on you" });
    await waiting.focus();
    await page.keyboard.press("Space");
    await expect(waiting).toHaveAttribute("aria-pressed", "true");
    // No seeded "Linked files" card asks anything.
    await expect(titles).toHaveCount(0);
    await expect(shown).toHaveText(/^No cards match\. 0 of \d+ cards$/);
    await expect(toggle).toHaveAccessibleName("Filters 1 on");
    // Closed again, the filter that is on stays in view as a chip.
    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
    const chip = page
      .getByRole("list", { name: "Filters on" })
      .getByRole("button", { name: "Remove filter Waiting on you" });
    await expect(chip).toBeVisible();
    await toggle.click();
    await page.screenshot({
      path: testInfo.outputPath(`board-sort-empty-${project}.png`),
    });

    const scanned = await scanWithTargets(
      page,
      '[data-testid="kanban-finder"]',
    );
    assertClean(scanned.violations, `finder ${project}`);
    expect(scanned.unjudged, "finder contrast undecided").toEqual([]);

    await page.getByRole("button", { name: "Clear filters" }).click();
    await expect(search).toHaveValue("");
    await expect(waiting).toHaveAttribute("aria-pressed", "false");
    await expect(page.getByRole("list", { name: "Filters on" })).toHaveCount(0);
    await expect(shown).toHaveText(/^(\d+) of \1 cards$/);
    await expect(
      page.getByRole("button", { name: "Clear filters" }),
    ).toHaveCount(0);

    expect(errors, "browser errors").toEqual([]);
  });

  test("search, sort and filters sit right above the columns and stay at the top while the board scrolls", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    // Short, so the board scrolls on every viewport.
    const width = page.viewportSize()?.width ?? 1280;
    await page.setViewportSize({ width, height: 420 });
    await page.goto(KANBAN_URL);
    await openFinder(page);
    // The board's one header row holds them, with "Board" kept in view.
    const bar = page.locator("[data-board-header]");
    await expect(bar).toBeVisible();
    await expect(bar.getByRole("heading", { name: "Board" })).toBeVisible();
    const strip = page.locator("[data-column-strip]");
    await expect(strip).toBeVisible();
    // The seed asks questions, yet nothing lists them apart from their
    // columns (DL-531 item 1): what waits on you is a column.
    await expect(
      page.locator('[data-board-card-id][aria-label*="open question"]').first(),
    ).toBeVisible();
    await expect(page.getByTestId("kanban-waiting")).toHaveCount(0);
    await expect(
      page.getByRole("heading", { name: "Waiting on you" }),
    ).toHaveCount(0);
    const barBox = await bar.boundingBox();
    const stripBox = await strip.boundingBox();
    if (barBox === null || stripBox === null) throw new Error("no box");
    expect(barBox.y + barBox.height).toBeLessThanOrEqual(stripBox.y + 1);

    // Scrolled to the end, the bar is still at the top, over the board.
    await page.evaluate(() =>
      window.scrollTo(0, document.documentElement.scrollHeight),
    );
    await expect
      .poll(() => page.evaluate(() => window.scrollY), {
        message: "the board scrolls",
      })
      .toBeGreaterThan(0);
    await expect
      .poll(async () => Math.round((await bar.boundingBox())?.y ?? -1))
      .toBe(0);
    await expect(
      page.getByRole("searchbox", { name: "Search cards" }),
    ).toBeInViewport();
    await expect(page.getByTestId("kanban-sort")).toBeInViewport();
    await expect(
      page.getByRole("button", { name: "Filters", exact: true }),
    ).toBeInViewport();
    // Opaque: what scrolls under it does not show through.
    expect(
      await bar.evaluate((el) => getComputedStyle(el).backgroundColor),
    ).not.toMatch(/rgba\(0, 0, 0, 0\)|transparent/);
    await page.screenshot({
      path: testInfo.outputPath(`board-finder-pinned-${project}.png`),
    });
    expect(errors, "browser errors").toEqual([]);
  });

  test("the phone layout keeps the finder inside the screen with full-size targets", async ({
    page,
  }, testInfo) => {
    test.skip(
      (page.viewportSize()?.width ?? 1280) > 500,
      "phone widths only; the desktop layout is judged by the test above",
    );
    await page.goto(KANBAN_URL);
    await openFinder(page);
    const toggle = page.getByRole("button", { name: "Filters", exact: true });
    await toggle.click();
    const width = page.viewportSize()?.width ?? 0;
    // "Board" stays in view beside the open search (DL-578 item 1).
    await expect(page.getByRole("heading", { name: "Board" })).toBeInViewport();
    for (const target of [
      page.getByRole("searchbox", { name: "Search cards" }),
      page.getByRole("button", { name: "Close search" }),
      page.getByTestId("kanban-sort"),
      toggle,
      page.getByTestId("kanban-filter-column"),
      page.getByTestId("kanban-filter-author"),
      page.getByTestId("kanban-filter-waiting"),
      page.getByTestId("kanban-filter-files"),
    ]) {
      const box = await target.boundingBox();
      expect(box, String(target)).not.toBeNull();
      if (box === null) continue;
      expect(box.height, `${target} height`).toBeGreaterThanOrEqual(44);
      expect(box.x, `${target} left`).toBeGreaterThanOrEqual(0);
      expect(box.x + box.width, `${target} right`).toBeLessThanOrEqual(width);
    }
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflow, "no sideways scroll").toBeLessThanOrEqual(0);
    await page.screenshot({
      path: testInfo.outputPath(
        `board-sort-phone-${testInfo.project.name}.png`,
      ),
      fullPage: true,
    });
  });
});
