import { assertClean, scanWithTargets } from "./a11y-scan";
import { BACKEND_URL } from "./backend";
import { assertOptionsDialogContrast } from "./options-dialog-contrast";
import { collectBrowserErrors } from "./console-collectors";
import { expect, type Page, test } from "./protocol-capture";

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
  pinned?: boolean;
  position?: number | null;
}

/** Pinned cards first in every sort, the latest change first among them. */
const pinnedFirst =
  (rest: (a: Card, b: Card) => number) =>
  (a: Card, b: Card): number => {
    const pa = a.pinned === true;
    const pb = b.pinned === true;
    if (pa !== pb) return pa ? -1 : 1;
    return pa ? b.updated_seq - a.updated_seq : rest(a, b);
  };

/** "Newest first": the card put on top last, then the newer. */
const newest = pinnedFirst(
  (a: Card, b: Card): number =>
    b.topped_seq - a.topped_seq || b.created_seq - a.created_seq,
);

/** "Your order": each card's place in its column as the desktop keeps it. */
const yours = pinnedFirst(
  (a: Card, b: Card): number =>
    (a.position ?? Number.MAX_SAFE_INTEGER) -
      (b.position ?? Number.MAX_SAFE_INTEGER) || b.updated_seq - a.updated_seq,
);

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

/**
 * Every column holds its cards in `cmp` order, by the board read's fields.
 * The board is shared with specs that comment on their cards while this one
 * runs, and activity moves a card (DL-619 item 2), so the screen and the read
 * are compared until both are taken at one board.
 */
async function expectOrder(
  page: Page,
  cmp: (a: Card, b: Card) => number,
  label: string,
): Promise<void> {
  await expect(async () => {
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
  }).toPass({ timeout: 20_000 });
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

/** The search's options, in their one fold under the field (DL-557). */
async function openOptions(page: Page): Promise<void> {
  const toggle = page.getByTestId("kanban-filters-toggle");
  if ((await toggle.getAttribute("aria-expanded")) === "false")
    await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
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
    // The options start folded (DL-557): nothing of them is drawn.
    await expect(page.getByTestId("kanban-sort")).toBeHidden();
    await openOptions(page);

    // Default: the board's own order, said as what the control does.
    await expect(page.getByTestId("kanban-sort")).toHaveText(
      "Sort: Your order",
    );
    await expect(
      page.getByRole("combobox", { name: "Sort:", exact: true }),
    ).toBeVisible();
    await expectOrder(page, yours, "your order");
    await page.screenshot({
      path: testInfo.outputPath(`board-sort-yours-${project}.png`),
    });

    await pickSort(page, "Newest first");
    await expectOrder(page, newest, "newest");
    await pickSort(page, "Oldest first");
    await expectOrder(
      page,
      pinnedFirst((a, b) => a.created_seq - b.created_seq),
      "oldest",
    );
    await pickSort(page, "Title A–Z");
    await expectOrder(
      page,
      pinnedFirst(
        (a, b) =>
          a.title.localeCompare(b.title, undefined, {
            sensitivity: "base",
            numeric: true,
          }) || newest(a, b),
      ),
      "title",
    );
    await pickSort(page, "Newest first");

    await page.keyboard.press("Escape");
    await expect(
      page.getByRole("dialog", { name: "Sort and filter" }),
    ).toBeHidden();
    // Search: every card left names the words; the count says how many.
    const search = page.getByRole("searchbox", { name: "Search cards" });
    await search.fill("linked files");
    const shownCount = page.getByTestId("kanban-shown");
    await expect(shownCount).toHaveAttribute("aria-busy", "false");
    const titles = page.locator("[data-column] [data-board-card-id]");
    await expect(titles.first()).toBeVisible();
    for (const label of await titles.evaluateAll((b) =>
      b.map((e) => e.getAttribute("aria-label") ?? ""),
    ))
      expect(label.toLowerCase()).toContain("linked files");
    const shown = page.getByTestId("kanban-shown");
    const n = await titles.count();
    await expect(shown).toHaveText(new RegExp(`^${n} of \\d+ cards$`));

    const toggle = page.getByTestId("kanban-filters-toggle");
    await expect(toggle).toHaveAccessibleName("Sort and filter");
    await expect(toggle).toHaveAttribute("aria-haspopup", "dialog");
    await toggle.focus();
    await page.keyboard.press("Enter");
    const dialog = page.getByRole("dialog", { name: "Sort and filter" });
    await expect(dialog).toBeVisible();
    await expect(dialog).toHaveAccessibleDescription(
      "Choose how to search, order and narrow the cards. Changes apply as you choose.",
    );
    const waiting = page
      .getByRole("group", { name: "Filters" })
      .getByRole("button", { name: "Waiting on you" });
    await waiting.focus();
    await page.keyboard.press("Space");
    await expect(waiting).toHaveAttribute("aria-pressed", "true");
    // No seeded "Linked files" card asks anything.
    await expect(titles).toHaveCount(0);
    await expect(shown).toHaveText(/^No cards match\. 0 of \d+ cards$/);
    // The fold says how many are on.
    await expect(toggle.locator("xpath=..").getByLabel("1 on")).toHaveText("1");
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(toggle).toBeFocused();
    const chip = page
      .getByRole("list", { name: "Filters on" })
      .getByRole("button", { name: "Remove filter Waiting on you" });
    await expect(chip).toBeVisible();
    await toggle.click();
    await expect(dialog).toHaveCSS("opacity", "1");
    await expect(dialog).toHaveCSS("transform", "none");
    // An opaque modal must own the painted space under its description.
    // Scanning only the dialog must not conceal a stacking defect.
    expect(
      await dialog.evaluate((el) => {
        const description = el.querySelector(
          '[data-slot="dialog-description"]',
        );
        if (description === null) throw new Error("dialog has no description");
        const box = description.getBoundingClientRect();
        const top = document.elementFromPoint(
          box.x + box.width / 2,
          box.y + box.height / 2,
        );
        return top !== null && el.contains(top);
      }),
      "dialog paints above the board",
    ).toBe(true);
    await page.screenshot({
      path: testInfo.outputPath(`board-sort-empty-${project}.png`),
    });

    await page.locator('[data-slot="dialog-overlay"]').evaluate(async (el) => {
      const animations = el.getAnimations();
      await Promise.all(animations.map((animation) => animation.finished));
    });
    await assertOptionsDialogContrast(page);

    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    expect(
      await page
        .locator('[data-slot="dialog-overlay"][data-state="closed"]')
        .count(),
      "a closed options dialog leaves no scrim above the board",
    ).toBe(0);
    const resting = await scanWithTargets(
      page,
      '[data-testid="kanban-finder"]',
    );
    assertClean(resting.violations, `resting finder ${project}`);
    expect(resting.unjudged, "resting finder contrast undecided").toEqual([]);
    await page.getByRole("button", { name: "Clear filters" }).click();
    await expect(search).toHaveValue("");
    await openOptions(page);
    await expect(waiting).toHaveAttribute("aria-pressed", "false");
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(page.getByRole("list", { name: "Filters on" })).toHaveCount(0);
    await expect(shown).toHaveText(/^(\d+) of \1 cards$/);
    await expect(
      page.getByRole("button", { name: "Clear filters" }),
    ).toHaveCount(0);

    expect(errors, "browser errors").toEqual([]);
  });

  test("the search box shows what the one board search finds, a word in a card's question included", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    await page.goto(KANBAN_URL);
    await openFinder(page);
    // "Fjord" is in the seeded release cards' questions, never in a title or
    // a card's own text, so only a search that reads the thread finds them.
    // Typed part way: the last word is the start of a word (DL-560).
    const search = page.getByRole("searchbox", { name: "Search cards" });
    await search.fill("Fjor");
    const shown = page.getByTestId("kanban-shown");
    await expect(shown).toHaveAttribute("aria-busy", "false");

    // The oracle is the devserver's own board search, the MCP's call.
    const res = await page.request.post(`${BACKEND_URL}/board_search`, {
      data: { query: "Fjor", mode: "keyword", every_word: true },
    });
    expect(res.ok(), `POST /board_search → ${res.status()}`).toBe(true);
    const answer = (await res.json()) as {
      cards: { id: string; reasons: { field: string }[] }[];
      modes: string[];
    };
    expect(answer.modes, "board embeddings ship off").toEqual(["keyword"]);
    const board = await readBoard(page);
    const onBoard = new Set(board.map((c) => c.id));
    const expected = answer.cards
      .map((c) => c.id)
      .filter((id) => onBoard.has(id));
    expect(expected.length, "a seeded card asks about Fjord").toBeGreaterThan(
      0,
    );
    for (const card of answer.cards)
      expect(card.reasons.map((r) => r.field)).toContain("question");
    const byId = new Map(board.map((c) => [c.id, c]));
    for (const id of expected)
      expect(byId.get(id)?.title.toLowerCase() ?? "").not.toContain("fjord");

    await expect
      .poll(async () =>
        (
          await page
            .locator("[data-column] [data-board-card-id]")
            .evaluateAll((cards) =>
              cards.map((c) => c.getAttribute("data-board-card-id") ?? ""),
            )
        ).sort(),
      )
      .toEqual([...expected].sort());
    await expect(shown).toHaveText(
      new RegExp(`^${expected.length} of \\d+ cards$`),
    );
    // Each was found in its thread, not its own text, and says where: its
    // best reason, a question or that question's answer.
    for (const id of expected) {
      const card = page.locator(`[data-column] [data-board-card-id="${id}"]`);
      await expect(card.locator("[data-match-mark]")).toHaveText(
        /^In an? (question|answer)$/,
      );
      await expect(card).toHaveAttribute(
        "aria-label",
        /, found in an? (question|answer)/,
      );
    }
    // With embeddings off, words are the only way offered.
    await expect(page.getByTestId("kanban-search-mode")).toHaveCount(0);
    await page.screenshot({
      path: testInfo.outputPath(`board-search-thread-${project}.png`),
    });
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
    await expect(page.getByTestId("kanban-filters-toggle")).toBeInViewport();
    // Opaque: what scrolls under it does not show through.
    expect(
      await bar.evaluate((el) => getComputedStyle(el).backgroundColor),
    ).not.toMatch(/rgba\(0, 0, 0, 0\)|transparent/);
    await page.screenshot({
      path: testInfo.outputPath(`board-finder-pinned-${project}.png`),
    });
    expect(errors, "browser errors").toEqual([]);
  });

  test("options stay reachable in a short view at 200% zoom without enlarging the finder", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    // A 480 x 682 panel at the app's 200% zoom is 240 x 341 CSS px.
    await page.setViewportSize({ width: 240, height: 341 });
    await page.goto(KANBAN_URL);
    // The finder opens in the board's one header row (DL-557), which holds
    // at the top only while it is no taller than half the view.
    await openFinder(page);
    const bar = page.locator("[data-board-header]");
    await expect(bar).toBeVisible();
    await page.evaluate(() =>
      document.documentElement.style.setProperty("--app-zoom", "2"),
    );
    const height = (await bar.boundingBox())?.height ?? 0;
    await openOptions(page);
    const dialog = page.getByRole("dialog", { name: "Sort and filter" });
    await expect(dialog).toBeInViewport();
    expect((await bar.boundingBox())?.height).toBe(height);
    const ids = [
      "kanban-sort",
      "kanban-filter-column",
      "kanban-filter-author",
      "kanban-filter-waiting",
      "kanban-filter-files",
      "kanban-filter-unreceived",
    ];
    await expect(dialog.getByTestId(ids[0])).toBeFocused();
    for (const id of ids.slice(1)) {
      await page.keyboard.press("Tab");
      await expect(dialog.getByTestId(id)).toBeFocused();
      await expect(dialog.getByTestId(id)).toBeInViewport();
    }
    await page.screenshot({
      path: testInfo.outputPath(`board-options-zoom-${project}.png`),
    });
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(page.getByTestId("kanban-filters-toggle")).toBeFocused();

    const barBox = await bar.boundingBox();
    const stripBox = await page.locator("[data-column-strip]").boundingBox();
    if (barBox === null || stripBox === null) throw new Error("no box");
    expect(barBox.y + barBox.height).toBeLessThanOrEqual(stripBox.y + 1);
    await page.screenshot({
      path: testInfo.outputPath(`board-finder-tall-scrolled-${project}.png`),
    });

    // Control: closed again in a wider view, it is short and sticks.
    await page.evaluate(() => window.scrollTo(0, 0));
    await page.setViewportSize({ width: 900, height: 341 });
    await expect(page.getByTestId("kanban-filters")).toBeHidden();
    await expect(bar).toHaveAttribute("data-sticky", "");
    await page.evaluate(() =>
      window.scrollTo(0, document.documentElement.scrollHeight),
    );
    await expect
      .poll(async () => Math.round((await bar.boundingBox())?.y ?? -1))
      .toBe(0);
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
    const toggle = page.getByTestId("kanban-filters-toggle");
    const width = page.viewportSize()?.width ?? 0;
    await expect(page.getByRole("heading", { name: "Board" })).toBeInViewport();
    for (const target of [
      page.getByRole("searchbox", { name: "Search cards" }),
      page.getByRole("button", { name: "Close search" }),
      toggle,
    ]) {
      const box = await target.boundingBox();
      if (box === null) throw new Error("finder target has no box");
      expect(box.height).toBeGreaterThanOrEqual(44);
      expect(box.x).toBeGreaterThanOrEqual(0);
      expect(box.x + box.width).toBeLessThanOrEqual(width);
    }
    await openOptions(page);
    for (const target of [
      page.getByTestId("kanban-sort"),
      page.getByTestId("kanban-filter-column"),
      page.getByTestId("kanban-filter-author"),
      page.getByTestId("kanban-filter-waiting"),
      page.getByTestId("kanban-filter-files"),
      page.getByTestId("kanban-filter-unreceived"),
      page
        .getByRole("dialog", { name: "Sort and filter" })
        .getByRole("button", { name: "Close" }),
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
