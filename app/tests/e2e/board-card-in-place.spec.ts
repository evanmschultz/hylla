import { AxeBuilder } from "./a11y-scan";
import { boardTile } from "./board-tile";
import { collectBrowserErrors } from "./console-collectors";
import { expect, type Page, test } from "./protocol-capture";
import { workWrite } from "./work-writes";

/**
 * A CARD OPENS IN THE BOARD'S OWN AREA, NEVER OVER IT (DL-460), and a card
 * asking something unopened wears a bubble until it is opened. Against the
 * LIVE devserver; every viewport project runs it, since the
 * phone renders this same screen.
 *
 * Each case mints its OWN cards, keyed by project and time, so no other spec
 * reads them and a retry starts from cards nobody has opened.
 */

const KANBAN_URL = "/kanban.html";
const ORCH = "e2e-orchestrator";
/** Past the first column, so a phone scrolls the strip to reach it. */
const COLUMN = "ready";
const ASKED = "Which strip padding?";

/**
 * Board cards, keyed by project and time, each in a serve session of its own:
 * a second write in one session is refused as stale (CAS). With `ask`, each
 * then asks one question.
 *
 * Only cards that ask go in the waiting list every spec's page shows at the
 * top, so the others never push another spec's card down it. A card put in
 * `waiting_on_human` is asked about by itself, so none is put there.
 */
function mint(
  project: string,
  what: string,
  count: number,
  where: { column: string; ask: boolean },
): { keys: string[]; ids: string[] } {
  const stamp = `${project}-${Date.now().toString(36)}`;
  const keys = Array.from(
    { length: count },
    (_, i) => `e2e-inplace-${what}-${stamp}-${i}`,
  );
  const ids = keys.map((key, i) => {
    const made = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: where.column,
      title: `In place ${what} ${i}`,
      body: "Minted by board-card-in-place.spec.ts.",
    }) as { node_id: string };
    if (where.ask) {
      workWrite("hylla_question_ask", {
        card_id: key,
        author: ORCH,
        title: ASKED,
        body: "Say how the strip should be padded.",
      });
    }
    return made.node_id;
  });
  return { keys, ids };
}

/** Where everything that scrolls around the board is, and where a card sits. */
async function place(page: Page, cardId: string) {
  return page.evaluate((id) => {
    const strip = document.querySelector<HTMLElement>(
      '[data-testid="kanban-board"] [data-column-strip]',
    );
    const button = document.querySelector<HTMLElement>(
      `[data-board-card-id="${id}"]`,
    );
    const column = button?.closest<HTMLElement>("[data-column]");
    const list = button?.parentElement;
    if (!strip || !button || !column || !list)
      throw new Error("the board is not laid out");
    const r = button.getBoundingClientRect();
    const scroller = document.scrollingElement ?? document.documentElement;
    return {
      page: Math.round(scroller.scrollTop),
      strip: Math.round(strip.scrollLeft),
      list: Math.round(list.scrollTop),
      column: column.dataset.column,
      x: Math.round(r.x),
      y: Math.round(r.y),
    };
  }, cardId);
}

/**
 * A pointerup listener on the window in the capture phase, put there before
 * the app's own scripts run. The board opens a pressed card as it is let go,
 * from a pointerup listener on the window past the capture phase, so this
 * one reads the board as the press left it. By the click the card is open
 * and the board hidden behind it.
 */
async function listenAheadOfTheApp(page: Page): Promise<void> {
  await page.addInitScript(() => {
    window.addEventListener(
      "pointerup",
      (e) => {
        (window as unknown as { __press?: (e: Event) => void }).__press?.(e);
      },
      true,
    );
  });
}

/**
 * Where the card sits the moment it is pressed open, read in the press itself,
 * before the app answers it. Other specs add and answer cards on the same
 * board, and a read landing between an earlier look and the press moves the
 * card: the board is put back as it was at the press, not at that look.
 */
async function armOpen(page: Page, cardId: string): Promise<void> {
  await page.evaluate((id) => {
    const w = window as unknown as {
      __open?: unknown;
      __press?: (e: Event) => void;
    };
    w.__open = undefined;
    w.__press = (e: Event) => {
      if (!(e.target instanceof Element)) return;
      const button = e.target.closest<HTMLElement>(
        `[data-board-card-id="${id}"]`,
      );
      if (button === null) return;
      w.__press = undefined;
      const strip = document.querySelector<HTMLElement>(
        '[data-testid="kanban-board"] [data-column-strip]',
      );
      const column = button.closest<HTMLElement>("[data-column]");
      const r = button.getBoundingClientRect();
      w.__open = {
        column: column?.dataset.column,
        strip: Math.round(strip?.scrollLeft ?? -1),
        list: Math.round(button.parentElement?.scrollTop ?? -1),
        x: Math.round(r.x),
        y: Math.round(r.y),
      };
    };
  }, cardId);
}

async function atOpen(page: Page): Promise<Where> {
  const at = await page.evaluate(
    () => (window as unknown as { __open?: Where }).__open,
  );
  expect(at, "the press that opened the card was read").toBeDefined();
  return at as Where;
}

/**
 * Where the card sits the moment the board comes back, read as the card's
 * view leaves the page: other specs add and answer cards on the same board,
 * and a read landing after that moment moves the board under any later look.
 */
async function armReturn(page: Page, cardId: string): Promise<void> {
  await page.evaluate((id) => {
    const w = window as unknown as { __back?: unknown };
    w.__back = undefined;
    const seen = new MutationObserver(() => {
      if (document.querySelector('[data-testid="kanban-card-detail"]')) return;
      seen.disconnect();
      const strip = document.querySelector<HTMLElement>(
        '[data-testid="kanban-board"] [data-column-strip]',
      );
      const button = document.querySelector<HTMLElement>(
        `[data-board-card-id="${id}"]`,
      );
      const column = button?.closest<HTMLElement>("[data-column]");
      const r = button?.getBoundingClientRect();
      const scroller = document.scrollingElement ?? document.documentElement;
      w.__back = {
        column: column?.dataset.column,
        strip: Math.round(strip?.scrollLeft ?? -1),
        list: Math.round(button?.parentElement?.scrollTop ?? -1),
        x: Math.round(r?.x ?? -1),
        y: Math.round(r?.y ?? -1),
        room: Math.round(
          scroller.scrollHeight - scroller.clientHeight - scroller.scrollTop,
        ),
      };
    });
    seen.observe(document.body, { childList: true, subtree: true });
  }, cardId);
}

/** Where a card sat, and, on the way back, how far the page could still scroll down. */
interface Where {
  column?: string;
  strip: number;
  list: number;
  x: number;
  y: number;
  room?: number;
}

async function atReturn(page: Page): Promise<Where> {
  await expect
    .poll(() =>
      page.evaluate(() => (window as unknown as { __back?: unknown }).__back),
    )
    .toBeDefined();
  return page.evaluate(() => (window as unknown as { __back: Where }).__back);
}

/**
 * The card left from is back where it was on screen. Short of that only when
 * the page is at the end of its scroll: cards added above push the card down
 * its column, and when that column is not the board's tallest the page does
 * not grow with it, so no scroll can bring the card back up. It then sits as
 * near as the page goes, lower than it was and never higher.
 */
function expectBackWhereItWas(back: Where, at: Where): void {
  const { y, room, ...rest } = back;
  const { y: atY, ...atRest } = at;
  expect(rest, "the same column, strip and list").toEqual(atRest);
  if ((room ?? 0) > 1) {
    expect(y, `the card where it was: ${JSON.stringify(back)}`).toBe(atY);
  } else {
    expect(
      y,
      `the page at its end: ${JSON.stringify(back)}`,
    ).toBeGreaterThanOrEqual(atY);
  }
}

test.describe("a card in the board's own area (live devserver)", () => {
  test("opens where the board was, never as a dialog, and Back returns to the same column and scroll", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    // A repeat of the case in the same millisecond mints its own cards too.
    const project = `${testInfo.project.name}-r${testInfo.repeatEachIndex}`;
    const errors = collectBrowserErrors(page);
    // Enough cards that the board scrolls to reach the first made, which the
    // newest-first order puts at its column's foot.
    const { ids } = mint(project, "scroll", 24, {
      column: COLUMN,
      ask: false,
    });
    const oldest = ids[0];
    await listenAheadOfTheApp(page);
    await page.goto(KANBAN_URL);
    const opener = await boardTile(page, oldest, { column: COLUMN });
    await expect(opener).toBeAttached({ timeout: 30_000 });
    // The strip at the card's column, and the page down to the card.
    await opener.scrollIntoViewIfNeeded();
    await expect(opener).toBeInViewport();
    const before = await place(page, oldest);
    expect(before.column).toBe(COLUMN);
    // On a phone the card's column is reached sideways, so the way back must
    // keep the strip's sideways place too, in WebKit as in Chromium.
    if ((page.viewportSize()?.width ?? 0) < 600) {
      expect(before.strip, "the strip is scrolled sideways").toBeGreaterThan(0);
    }
    expect(
      before.page + before.strip + before.list,
      `the board is scrolled before the card opens: ${JSON.stringify(before)}`,
    ).toBeGreaterThan(0);
    await page.screenshot({
      path: testInfo.outputPath(`inplace-1-board-${project}.png`),
    });

    await armOpen(page, oldest);
    await opener.click();
    const opened = await atOpen(page);
    expect(opened, "the press was on the card, in its column").toEqual(
      expect.objectContaining({ column: COLUMN }),
    );
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    // In the page, not drawn over it.
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect(detail).toHaveAccessibleName("In place scroll 0");
    await expect(page.getByTestId("kanban-board")).toBeHidden();
    // Back leads the card's own one bar; no board header row stands over it
    // (DL-607).
    await expect(page.locator("[data-board-header]")).toHaveCount(0);
    const toBoard = detail
      .getByTestId("kanban-card-bar")
      .getByRole("button", { name: "Back" });
    await expect(toBoard).toBeVisible();
    // It fills the board's whole place, edge to edge and top to bottom, with
    // no box, border or padding round it (DL-605 item 1).
    const viewport = page.viewportSize();
    if (viewport === null) throw new Error("no viewport");
    const card = await detail.boundingBox();
    if (card === null) throw new Error("the card is not laid out");
    expect(card.x, "from the left edge").toBeLessThanOrEqual(1);
    expect(card.y, "from the top edge").toBeLessThanOrEqual(1);
    expect(card.width).toBeGreaterThanOrEqual(viewport.width - 1);
    expect(
      Math.abs(card.y + card.height - viewport.height),
      "to the bottom edge",
    ).toBeLessThanOrEqual(1);
    expect(
      await detail.evaluate((el) => {
        const s = getComputedStyle(el);
        return [s.borderTopWidth, s.borderLeftWidth, s.borderRadius];
      }),
    ).toEqual(["0px", "0px", "0px"]);
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="kanban-card-detail"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await page.screenshot({
      path: testInfo.outputPath(`inplace-2-card-${project}.png`),
    });

    // Back by keyboard: the board as it was, focus on the card left from.
    await toBoard.focus();
    await armReturn(page, oldest);
    await page.keyboard.press("Enter");
    await expect(detail).toBeHidden();
    await expect(opener).toBeFocused();
    expectBackWhereItWas(await atReturn(page), opened);
    await page.screenshot({
      path: testInfo.outputPath(`inplace-3-back-${project}.png`),
    });

    // Escape is the same way back, and the card left from is where it was
    // even when cards were added above it meanwhile. One from the middle of
    // its column, in the middle of the screen, so the page has room below to
    // scroll the card back up.
    const middle = ids[12];
    const inMiddle = page.locator(`[data-board-card-id="${middle}"]`);
    await inMiddle.evaluate((el) => el.scrollIntoView({ block: "center" }));
    await expect(inMiddle).toBeInViewport();
    await armOpen(page, middle);
    await inMiddle.click();
    const reopened = await atOpen(page);
    await expect(detail).toHaveAccessibleName("In place scroll 12");
    const { ids: added } = mint(project, "above", 3, {
      column: COLUMN,
      ask: false,
    });
    await expect(
      page.locator(`[data-board-card-id="${added[2]}"]`),
    ).toBeAttached({ timeout: 30_000 });
    await armReturn(page, middle);
    await page.keyboard.press("Escape");
    await expect(detail).toBeHidden();
    await expect(inMiddle).toBeFocused();
    const back = await atReturn(page);
    expect(
      back.room,
      "the page had room to scroll the card back up",
    ).toBeGreaterThan(1);
    expectBackWhereItWas(back, reopened);
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a card asking something unopened wears a bubble, cleared on open and kept cleared", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const {
      keys: [key],
      ids: [id],
    } = mint(project, "bubble", 1, { column: "backlog", ask: true });
    const title = "In place bubble 0";
    await page.goto(KANBAN_URL);
    const opener = await boardTile(page, id, { column: "backlog" });
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await expect(opener).toHaveAccessibleName(
      `Open ${title}, 1 open question, new`,
    );
    // The bubble sits on the card's tile, the box its border draws.
    const tile = opener.locator("xpath=ancestor::*[@data-board-card-tile][1]");
    const bubble = tile.locator("[data-unseen]");
    await expect(bubble).toBeVisible();
    // On the card's upper-right corner, and not cut off by the column.
    const b = await bubble.boundingBox();
    const o = await tile.boundingBox();
    if (b === null || o === null) throw new Error("not laid out");
    expect(Math.abs(b.x + b.width / 2 - (o.x + o.width))).toBeLessThanOrEqual(
      3,
    );
    expect(Math.abs(b.y + b.height / 2 - o.y)).toBeLessThanOrEqual(3);
    expect(
      await bubble.evaluate((el) => {
        const r = el.getBoundingClientRect();
        const hit = document.elementFromPoint(r.x + 2, r.y + r.height / 2);
        return hit === el || el.parentElement?.contains(hit) === true;
      }),
      "the bubble is drawn, not clipped",
    ).toBe(true);
    await opener.screenshot({
      path: testInfo.outputPath(`bubble-1-new-${project}.png`),
    });

    await opener.click();
    await page.getByTestId("kanban-card-back").click();
    await expect(opener).toHaveAccessibleName(`Open ${title}, 1 open question`);
    await expect(bubble).toHaveCount(0);
    await opener.screenshot({
      path: testInfo.outputPath(`bubble-2-opened-${project}.png`),
    });

    // A reload is a relaunch: still opened.
    await page.reload();
    await expect(opener).toHaveAccessibleName(
      `Open ${title}, 1 open question`,
      { timeout: 30_000 },
    );
    await expect(bubble).toHaveCount(0);

    // Asked something new, it wears the bubble again.
    workWrite("hylla_question_ask", {
      card_id: key,
      author: ORCH,
      title: "And the margin?",
      body: "Say how much margin the strip takes.",
    });
    await expect(opener).toHaveAccessibleName(
      `Open ${title}, 2 open questions, new`,
      { timeout: 30_000 },
    );
    await expect(bubble).toBeVisible();
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
