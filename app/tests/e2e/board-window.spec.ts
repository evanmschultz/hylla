import { BACKEND_URL } from "./backend";
import { ownStamp } from "./board-own-column";
import { pickCardAction } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import { expect, type Page, test } from "./protocol-capture";

/**
 * A long column draws only the cards near view and more as the reader goes
 * down (card speed-1-window-the-board-2026-11-12), on the real devserver in a
 * real engine: jsdom has no layout, and this is a property of layout.
 *
 * The board scrolls as one page, and every column stretches to the tallest.
 * Two long columns side by side, one with tall tiles, one with short: a jump
 * to the page's end must never leave the short one showing blank space where
 * its cards should be.
 *
 * SEED CONTRACT: adds three columns of its own, each named for this run, and
 * fills them with cards of its own; deletes all it made at the end, through
 * the backend and not the page, even when the seeding stops part way.
 */

/** Cards per long column: past the first draw of 30, and a few pages more. */
const CARDS = 130;
/**
 * Cards in the move's target: past the first draw, and near enough that
 * a draw which followed the move to its landing would reach it.
 */
const NEAR = 45;
/** The tiles a column draws at first. */
const PAGE = 30;
/** Long enough to wrap over several lines of a tile. */
const LONG =
  "with a title long enough to wrap over several lines of its tile, so this column's tiles are much taller than its neighbour's";

/**
 * The visible cut columns showing blank space where cards should be: every
 * column in view holds all its cards, or its last drawn tile reaches the
 * bottom of what the reader sees of it.
 */
async function blankColumns(page: Page): Promise<string[]> {
  return (
    (await columnsInView(page))
      // An unread count is never taken for a column drawn whole.
      .filter((c) => !(c.drawn >= c.count) && c.end < c.reach - 1)
      .map(
        (c) =>
          `${c.name}: ${c.drawn}/${c.count} drawn, ${Math.round(c.reach - c.end)}px blank`,
      )
  );
}

/** What the reader sees of each column in view. */
interface InView {
  name: string;
  /** Tiles drawn, and cards the column holds. */
  drawn: number;
  count: number;
  /** The last drawn tile's bottom, and the lowest point seen of the list. */
  end: number;
  reach: number;
}

function columnsInView(page: Page): Promise<InView[]> {
  return page.evaluate(() => {
    const strip = document.querySelector("[data-column-strip]");
    if (strip === null) throw new Error("no column strip");
    let scroller: Element | null = strip.parentElement;
    while (
      scroller !== null &&
      !(
        /(auto|scroll)/.test(getComputedStyle(scroller).overflowY) &&
        scroller.scrollHeight > scroller.clientHeight
      )
    )
      scroller = scroller.parentElement;
    // No element scrolls the board: the page itself does, and the reader
    // sees the window.
    const view = scroller?.getBoundingClientRect() ?? {
      top: 0,
      bottom: innerHeight,
    };
    const across = strip.getBoundingClientRect();
    const top = Math.max(0, view.top);
    const bottom = Math.min(innerHeight, view.bottom);
    const left = Math.max(0, across.left);
    const right = Math.min(innerWidth, across.right);
    const seen: {
      name: string;
      drawn: number;
      count: number;
      end: number;
      reach: number;
    }[] = [];
    for (const s of document.querySelectorAll<HTMLElement>(
      "section[data-column]",
    )) {
      const r = s.getBoundingClientRect();
      if (r.bottom <= top || r.top >= bottom) continue;
      if (r.right <= left || r.left >= right) continue;
      const name = s.dataset.column ?? "";
      // Board cards and a run's steps alike.
      const drawn = s.querySelectorAll("[data-board-card-id], [data-step-key]");
      const count = Number(
        s.querySelector(`[data-testid="kanban-count-${name}"]`)?.textContent,
      );
      // The column's own list: it stretches with the section to the page's
      // end. Its drawn end is the bottom of its last tile.
      const list = s.lastElementChild;
      const tiles = [...(list?.children ?? [])].filter(
        (t) => !t.hasAttribute("data-window-room"),
      );
      const end = tiles.at(-1)?.getBoundingClientRect().bottom ?? r.top;
      const inner =
        list === null
          ? r.bottom
          : list.getBoundingClientRect().bottom -
            parseFloat(getComputedStyle(list).paddingBottom);
      const reach = Math.min(bottom, inner);
      seen.push({ name, drawn: drawn.length, count, end, reach });
    }
    return seen;
  });
}

/** Moves the page's scroller to its very end. */
function jumpToEnd(page: Page): Promise<void> {
  return page.evaluate(() => {
    let el: Element | null = document.querySelector("[data-column-strip]");
    while (
      el !== null &&
      !(
        /(auto|scroll)/.test(getComputedStyle(el).overflowY) &&
        el.scrollHeight > el.clientHeight
      )
    )
      el = el.parentElement;
    const scroller = el ?? document.scrollingElement;
    if (scroller !== null) scroller.scrollTop = scroller.scrollHeight;
  });
}

const drawnIn = (page: Page, column: string) =>
  page.locator(`section[data-column="${column}"] [data-board-card-id]`).count();

/**
 * Deletes the cards and columns a run made, through the backend, so it works
 * whatever the page shows or failed to load. Each card is read first for its
 * version now and its thread. Returns what it could not delete.
 */
async function cleanUp(
  request: Page["request"],
  cards: readonly string[],
  columns: readonly string[],
): Promise<string[]> {
  const left: string[] = [];
  const remove = async (id: string): Promise<void> => {
    const read = await request.get(`${BACKEND_URL}/kanban_card`, {
      params: { id },
    });
    if (!read.ok()) {
      left.push(`read ${id}: ${read.status()} ${await read.text()}`);
      return;
    }
    const { free_card: card } = (await read.json()) as {
      free_card: {
        id: string;
        version: string;
        comments: { id: string }[];
      } | null;
    };
    if (card === null) {
      left.push(`read ${id}: no such card`);
      return;
    }
    const gone = await request.post(`${BACKEND_URL}/card_delete`, {
      data: {
        card_id: card.id,
        card_version: card.version,
        thread: card.comments.map((c) => c.id),
      },
    });
    if (!gone.ok()) left.push(`delete ${id}: ${await gone.text()}`);
  };
  for (let i = 0; i < cards.length; i += 10)
    await Promise.all(
      cards.slice(i, i + 10).map((id) =>
        remove(id).catch((e: unknown) => {
          left.push(`${id}: ${String(e)}`);
        }),
      ),
    );
  for (const name of columns) {
    const removed = await request
      .post(`${BACKEND_URL}/board_column`, { data: { op: "remove", name } })
      .catch((e: unknown) => String(e));
    if (typeof removed === "string") left.push(`remove ${name}: ${removed}`);
    else if (!removed.ok())
      left.push(`remove ${name}: ${await removed.text()}`);
  }
  return left;
}

test.describe("a long column draws what is near view", () => {
  test("two long columns side by side: a jump to the page's end shows no blank column, and both reach their last card; a move from the opened card keeps the window", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    test.skip(
      !["webkit-1280x800", "webkit-375x667", "desktop-1280x800"].includes(
        project,
      ),
      "the window is a property of layout at desktop and phone width; other widths add time and no case",
    );
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const stamp = ownStamp(testInfo).toLowerCase();
    const tall = `e2e-window-tall-${stamp}`;
    const short = `e2e-window-short-${stamp}`;
    const near = `e2e-window-near-${stamp}`;
    const columns: string[] = [];
    const made: string[] = [];
    let failed = false;
    try {
      for (const name of [tall, short, near]) {
        const added = await page.request.post(`${BACKEND_URL}/board_column`, {
          data: { op: "add", name, label: name },
        });
        if (added.ok()) columns.push(name);
        expect(added.ok(), `add ${name}: ${added.status()}`).toBe(true);
      }
      const make = async (column: string, i: number, title: string) => {
        const answer = await page.request.post(`${BACKEND_URL}/card_create`, {
          data: { key: `${column}-${i}`, title, body: "", column },
        });
        expect(
          answer.ok(),
          `create ${column} ${i}: ${await answer.text()}`,
        ).toBe(true);
        made.push(((await answer.json()) as { node_id: string }).node_id);
      };
      for (let i = 0; i < CARDS; i += 10) {
        const batch: Promise<void>[] = [];
        for (let j = i; j < Math.min(CARDS, i + 10); j++) {
          batch.push(make(tall, j, `Tall ${j} ${stamp} ${LONG}`));
          batch.push(make(short, j, `Short ${j} ${stamp}`));
          if (j < NEAR) batch.push(make(near, j, `Near ${j} ${stamp}`));
        }
        // Every create in the batch ends before the first failure is
        // thrown, so the cleanup knows each card that was made.
        const failure = (await Promise.allSettled(batch)).find(
          (s): s is PromiseRejectedResult => s.status === "rejected",
        );
        if (failure !== undefined) throw failure.reason;
      }

      await page.goto("/kanban.html");
      for (const [name, count] of [
        [tall, CARDS],
        [short, CARDS],
        [near, NEAR],
      ] as const)
        await expect(page.getByTestId(`kanban-count-${name}`)).toHaveText(
          String(count),
          { timeout: 30_000 },
        );
      for (const name of [tall, short, near])
        expect(await drawnIn(page, name)).toBe(PAGE);

      // A move from the opened card (a tile's face holds no column control,
      // card "Board UI Fixes"), from a long column into one whose end is
      // near enough that a draw following the move would reach it, draws no
      // more of either on the way back: the window holds.
      await page
        .locator(`section[data-column="${tall}"] [data-board-card-id]`)
        .first()
        .click();
      const detail = page.getByTestId("kanban-card-detail");
      await expect(detail).toBeVisible();
      await pickCardAction(page, detail, near);
      await expect(page.getByTestId(`kanban-count-${near}`)).toHaveText(
        String(NEAR + 1),
      );
      await page.getByTestId("kanban-card-back").click();
      await expect(detail).toBeHidden();
      await expect(page.getByTestId(`kanban-count-${tall}`)).toHaveText(
        String(CARDS - 1),
      );
      expect(await drawnIn(page, tall)).toBe(PAGE);
      expect(await drawnIn(page, near)).toBe(PAGE);
      await page.reload();
      await expect(page.getByTestId(`kanban-count-${tall}`)).toHaveText(
        String(CARDS - 1),
        { timeout: 30_000 },
      );

      // Each column in turn, brought into view across; then jump to the
      // page's end until the column is drawn whole. No column in view ever
      // shows blank space where its cards should be.
      for (const [name, total] of [
        [tall, CARDS - 1],
        [short, CARDS],
      ] as const) {
        await page
          .locator(`section[data-column="${name}"]`)
          .evaluate((s) =>
            s.scrollIntoView({ inline: "start", block: "nearest" }),
          );
        for (let jump = 0; jump < 20; jump++) {
          await jumpToEnd(page);
          // A blank may show for a few frames while the next tiles draw; one
          // that lasts a second is a fault.
          await expect
            .poll(() => blankColumns(page), {
              message: `after jump ${jump} in ${name}`,
              timeout: 1_000,
            })
            .toEqual([]);
          if ((await drawnIn(page, name)) >= total) break;
        }
        expect(
          await drawnIn(page, name),
          JSON.stringify(await columnsInView(page)),
        ).toBe(total);
      }
      await page.screenshot({
        path: testInfo.outputPath(`board-window-${project}.png`),
      });
      expect(errors, errors.join("\n")).toHaveLength(0);
    } catch (e) {
      failed = true;
      throw e;
    } finally {
      const left = await cleanUp(page.request, made, columns);
      // A failure already thrown stays the one reported; what the cleanup
      // left is noted beside it.
      if (failed && left.length > 0)
        testInfo.annotations.push({
          type: "cleanup left",
          description: left.join("\n"),
        });
      if (!failed) expect(left, "the cleanup left").toEqual([]);
    }
  });
});
