import { expect, type Page, test } from "@playwright/test";

import { assertClean, scanWithTargets } from "./a11y-scan";
import { BACKEND_URL } from "./backend";
import { collectBrowserErrors } from "./console-collectors";

/**
 * Sorting and filtering the board against the LIVE devserver (HYLLA.md §9).
 * The phone app renders this same screen, so every viewport project runs it.
 *
 * The oracle is the board read itself: every card carries the write that made
 * it (`created_seq`), which never changes, so the order on screen is checked
 * against it even while other specs answer, attach to or delete seeded cards.
 * Only cards present in both reads are compared, for the same reason.
 */

const KANBAN_URL = "/kanban.html";

interface Card {
  id: string;
  title: string;
  column: string;
  created_seq: number;
  updated_seq: number;
  attachments?: unknown[];
}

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

async function pickSort(page: Page, name: string): Promise<void> {
  await page.getByTestId("kanban-sort").click();
  await page.getByRole("option", { name, exact: true }).click();
  await expect(page.getByTestId("kanban-sort")).toHaveText(name);
}

test.describe("board sort and filter (live devserver)", () => {
  test("orders every column newest first, re-sorts, searches, filters and clears", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    await page.goto(KANBAN_URL);
    const finder = page.getByTestId("kanban-finder");
    await expect(finder).toBeVisible({ timeout: 30_000 });
    await expect(page.locator("[data-board-card-id]").first()).toBeVisible();

    // Default: newest first.
    await expect(page.getByTestId("kanban-sort")).toHaveText("Newest first");
    await expectOrder(page, (a, b) => b.created_seq - a.created_seq, "newest");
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
        }) || b.created_seq - a.created_seq,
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

    // A filter, reached and pressed from the keyboard.
    const toggle = page.getByRole("button", { name: "Filters", exact: true });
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
    await expect(shown).toHaveText(/^(\d+) of \1 cards$/);
    await expect(
      page.getByRole("button", { name: "Clear filters" }),
    ).toHaveCount(0);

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
    const finder = page.getByTestId("kanban-finder");
    await expect(finder).toBeVisible({ timeout: 30_000 });
    const toggle = page.getByRole("button", { name: "Filters", exact: true });
    await toggle.click();
    const width = page.viewportSize()?.width ?? 0;
    for (const target of [
      page.getByRole("searchbox", { name: "Search cards" }),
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
