import type { Locator, Page, TestInfo } from "@playwright/test";
import { clearCardDrafts } from "./board-drafts";
import { ORCH, type OwnCard } from "./board-own-card";
import { ownStamp } from "./board-own-column";
import { boardTile } from "./board-tile";
import { expect, test } from "./strict-page";
import { type WorkCall, workWrites } from "./work-writes";

/**
 * A LONG THREAD OPENS IN STAGES, against the live devserver, in a real
 * browser: only here do real layout and real scrolling exist. A card with
 * more than 30 comments draws its last 30 first, then the earlier ones in
 * pieces of 30, one a frame, nearest first, each piece holding the view
 * (`src/features/kanban/threadStaging.ts`). A thread of 30 or fewer, and a
 * card opened on a linked comment, draw whole at once.
 *
 * Each test makes its own cards in one serve session, and archives them when
 * it ends: a card of 100 comments is heavy for the shared board.
 */

const KANBAN_URL = "/kanban.html";
/** Enough for the first 30 and three pieces after them: 30, 30 and 10. */
const LONG = 100;
/** The longest thread drawn whole at once (`THREAD_FIRST`). */
const SHORT = 30;
/** Writes every other seeded comment, and the comment that comes late. */
const OTHER = "e2e-builder";
const LATE_NOTE = "Written while the long thread was still coming in.";
const FILLER =
  "The build ran green on the branch, and this note names each step that changed since the last read of this card. ";
/** The comment's fold bar names its author: "Show comment by …" or "Hide …". */
const foldBarOf = (author: string) =>
  new RegExp(`^(Show|Hide) comment by ${author}$`);

/** Comment `n`, counted from 1: 100 to 300 characters, so rows differ. */
function bodyOf(n: number): string {
  const length = 100 + ((n * 37) % 200);
  return `Comment ${n}: ${FILLER.repeat(3)}`.slice(0, length).trimEnd();
}

/** A card of this test's own and its comments' ids, oldest first. */
interface LongCard extends OwnCard {
  ids: string[];
}

/** Cards the running test made: archived after it, whatever its end. */
const made: OwnCard[] = [];

/**
 * A card with `comments` comments, made in one serve session. The first is
 * the orchestrator's, the next another writer's, and so on; none notifies.
 */
function longCard(info: TestInfo, what: string, comments: number): LongCard {
  const stamp = ownStamp(info);
  const key = `e2e-long-thread-${what}-${stamp}`.toLowerCase();
  const title = `Long thread ${stamp}`;
  const calls: WorkCall[] = [
    [
      "hylla_card_create",
      {
        card_id: key,
        author: ORCH,
        column: "backlog",
        title,
        body: "Made by board-long-thread.spec.ts.",
      },
    ],
  ];
  for (let n = 1; n <= comments; n += 1)
    calls.push([
      "hylla_card_comment",
      {
        card_key: key,
        author: n % 2 === 1 ? ORCH : OTHER,
        body: bodyOf(n),
        notify: false,
      },
    ]);
  const results = workWrites(calls) as { node_id: string }[];
  const card = { key, id: results[0].node_id, title };
  made.push(card);
  return { ...card, ids: results.slice(1).map((r) => r.node_id) };
}

/** What the page saw of the open card's thread (see {@link watchThread}). */
interface Watch {
  /** The row count each time it changed, from the first row on. */
  counts: number[];
  /** The last comment's top on the screen each frame, once it was seen. */
  tops: number[];
  /** The card body's top on the screen in the same frames. */
  bodyTops: number[];
  /** The row count in the frame the first top was taken. */
  countAtFirstTop: number | null;
  done: boolean;
  /** Stopped at its limit before every row was in. */
  timedOut: boolean;
}

/**
 * Watches card `cardId`'s thread from before the press that opens it. A
 * `MutationObserver` notes the row count at each change; a frame loop, once
 * comment `lastId` is seen in the card's body, takes its top each frame. Both
 * stop ten frames after `total` rows are in, or after 20 s.
 */
async function watchThread(
  page: Page,
  cardId: string,
  total: number,
  lastId: string | null,
): Promise<void> {
  await page.evaluate(
    ({ cardId, total, lastId }) => {
      const w: Watch = {
        counts: [],
        tops: [],
        bodyTops: [],
        countAtFirstTop: null,
        done: false,
        timedOut: false,
      };
      (window as unknown as { __longThread: Watch }).__longThread = w;
      const rows = (): HTMLElement[] => {
        const detail = [
          ...document.querySelectorAll<HTMLElement>(
            '[data-testid="kanban-card-detail"]',
          ),
        ].find((d) => d.dataset.cardId === cardId);
        return [
          ...(detail?.querySelectorAll<HTMLElement>(
            '[data-testid="kanban-thread"] li[data-entry-id]',
          ) ?? []),
        ];
      };
      const note = () => {
        const n = rows().length;
        if (n > 0 && n !== w.counts[w.counts.length - 1]) w.counts.push(n);
      };
      const observer = new MutationObserver(note);
      observer.observe(document.body, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: ["data-card-id"],
      });
      const started = performance.now();
      let after = 0;
      const frame = () => {
        note();
        const all = rows();
        if (lastId !== null) {
          const last = all.find((r) => r.dataset.entryId === lastId);
          const body = last?.closest('[data-testid="kanban-card-body"]');
          if (last !== undefined && body != null) {
            const row = last.getBoundingClientRect();
            const room = body.getBoundingClientRect();
            const seen =
              row.height > 0 &&
              row.top < Math.min(room.bottom, window.innerHeight) &&
              row.bottom > Math.max(room.top, 0);
            if (seen || w.tops.length > 0) {
              if (w.tops.length === 0) w.countAtFirstTop = all.length;
              w.tops.push(row.top);
              w.bodyTops.push(room.top);
            }
          }
        }
        if (all.length >= total) after += 1;
        if (after > 10 || performance.now() - started > 20_000) {
          w.timedOut = all.length < total;
          w.done = true;
          observer.disconnect();
          return;
        }
        requestAnimationFrame(frame);
      };
      requestAnimationFrame(frame);
    },
    { cardId, total, lastId },
  );
}

/** What {@link watchThread} has seen so far. */
function watched(page: Page): Promise<Watch> {
  return page.evaluate(
    () => (window as unknown as { __longThread: Watch }).__longThread,
  );
}

/** Waits for {@link watchThread} to stop, and gives what it saw. */
async function watchedToEnd(page: Page): Promise<Watch> {
  await expect
    .poll(async () => (await watched(page)).done, {
      message: "the page's watch of the thread ended",
      timeout: 30_000,
    })
    .toBe(true);
  return watched(page);
}

/** Opens `card` from the board, watched from before the press. */
async function openWatched(
  page: Page,
  card: LongCard,
  lastId: string | null,
): Promise<Locator> {
  await page.goto(KANBAN_URL);
  const opener = await boardTile(page, card.id);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await watchThread(page, card.id, card.ids.length, lastId);
  await opener.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toHaveAttribute("data-card-id", card.id);
  return detail;
}

/** The open card's thread rows. */
function rowsOf(detail: Locator): Locator {
  return detail.getByTestId("kanban-thread").locator("li[data-entry-id]");
}

/** The entry ids of the open card's rows, top to bottom. */
function rowIds(detail: Locator): Promise<(string | null)[]> {
  return rowsOf(detail).evaluateAll((rows) =>
    rows.map((r) => r.getAttribute("data-entry-id")),
  );
}

/**
 * A wheel turn over the card body, from a point with no control under it: a
 * details button opens its popover on hover, and the open popover then takes
 * the wheel.
 */
async function wheel(page: Page, body: Locator, dy: number): Promise<void> {
  const at = await body.evaluate((el) => {
    const CONTROL =
      'a, button, input, select, summary, textarea, [role="button"], [role="link"], [aria-haspopup]';
    const r = el.getBoundingClientRect();
    for (let y = r.top + 40; y < r.bottom - 4; y += 8) {
      for (const x of [r.left + 4, r.left + r.width / 2, r.right - 8]) {
        const hit = document.elementFromPoint(x, y);
        if (hit === null || !el.contains(hit)) continue;
        let control = false;
        for (let n: Element | null = hit; n !== null && n !== el; ) {
          if (n.matches(CONTROL)) control = true;
          n = n.parentElement;
        }
        if (!control) return { x, y };
      }
    }
    return null;
  });
  if (at === null)
    throw new Error("no point in the card body without a control under it");
  await page.mouse.move(at.x, at.y);
  await page.mouse.wheel(0, dy);
}

test.describe("a long thread opens in stages (live devserver)", () => {
  test.afterEach(async ({ page }) => {
    const cards = made.splice(0);
    if (cards.length === 0) return;
    // Off the board page first, so no late save or read follows the archive.
    await page.goto("about:blank");
    try {
      for (const card of cards) await clearCardDrafts(page.request, card.id);
    } finally {
      // Newest first: a card that links another's comment goes before it.
      workWrites(
        cards
          .reverse()
          .map(
            (card): WorkCall => [
              "hylla_card_archive",
              { card_key: card.key, author: ORCH },
            ],
          ),
      );
    }
  });

  test("the whole thread arrives in pieces, and the last comment does not move on the screen", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const card = longCard(testInfo, "still", LONG);
    const lastId = card.ids[card.ids.length - 1];
    const detail = await openWatched(page, card, lastId);
    const seen = await watchedToEnd(page);
    const said = JSON.stringify(seen);

    expect(seen.timedOut, `every row came in: ${said}`).toBe(false);
    // Staged: the first rows drawn were fewer than the thread, and more came
    // in more than one step, each adding rows.
    expect(seen.counts[0], `the first count seen: ${said}`).toBeLessThan(LONG);
    expect(seen.counts.length, `the counts seen: ${said}`).toBeGreaterThan(2);
    for (let i = 1; i < seen.counts.length; i += 1)
      expect(seen.counts[i], `the counts seen: ${said}`).toBeGreaterThan(
        seen.counts[i - 1],
      );
    expect(seen.counts[seen.counts.length - 1]).toBe(LONG);

    // The view held: sampled from before the pieces came to after the last.
    expect(
      seen.countAtFirstTop,
      `the last comment was seen before the pieces came: ${said}`,
    ).toBeLessThan(LONG);
    const first = seen.tops[0];
    const moved = seen.tops.filter((top) => Math.abs(top - first) > 1);
    expect(moved, `the last comment's top each frame: ${said}`).toEqual([]);

    // Every comment in, in the order written.
    await expect(rowsOf(detail)).toHaveCount(LONG);
    expect(await rowIds(detail)).toEqual(card.ids);
  });

  test("a comment written while the pieces come is shown last, after every earlier one", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const card = longCard(testInfo, "late", LONG);
    const detail = await openWatched(page, card, null);
    // The first rows are drawn: the rest come now, or have just come.
    await expect
      .poll(async () => (await watched(page)).counts.length, {
        message: "the first rows were drawn",
        timeout: 15_000,
      })
      .toBeGreaterThan(0);
    const [late] = workWrites([
      [
        "hylla_card_comment",
        { card_key: card.key, author: OTHER, body: LATE_NOTE },
      ],
    ]) as { node_id: string }[];

    const rows = rowsOf(detail);
    await expect(rows).toHaveCount(LONG + 1, { timeout: 15_000 });
    await expect(rows.last()).toHaveAttribute("data-entry-id", late.node_id);
    await expect(rows.last()).toContainText(LATE_NOTE);
    expect(await rowIds(detail)).toEqual([...card.ids, late.node_id]);
  });

  test("scrolling to the top reaches the first comment, with every row in", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const card = longCard(testInfo, "top", LONG);
    const detail = await openWatched(page, card, null);
    await expect
      .poll(async () => (await watched(page)).counts.length, {
        message: "the first rows were drawn",
        timeout: 15_000,
      })
      .toBeGreaterThan(0);
    const body = detail.getByTestId("kanban-card-body");
    // As a reader does, at once: turned up until the body stands at its top.
    await expect(async () => {
      await wheel(page, body, -100_000);
      expect(await body.evaluate((el) => el.scrollTop)).toBeLessThanOrEqual(1);
    }).toPass({ timeout: 15_000 });

    // No false top: what shows first is the first comment, all rows in.
    const rows = rowsOf(detail);
    await expect(rows).toHaveCount(LONG);
    const first = rows.first();
    await expect(first).toHaveAttribute("data-entry-id", card.ids[0]);
    await expect(first).toBeInViewport();
    await expect(
      first.getByRole("button", { name: foldBarOf(ORCH) }),
    ).toBeVisible();
    expect(await body.evaluate((el) => el.scrollTop)).toBeLessThanOrEqual(1);
  });

  test("a thread of 30 comments is drawn whole at once", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const card = longCard(testInfo, "short", SHORT);
    const detail = await openWatched(page, card, null);
    const seen = await watchedToEnd(page);
    expect(seen.timedOut, JSON.stringify(seen)).toBe(false);
    expect(seen.counts, "the row counts seen").toEqual([SHORT]);
    expect(await rowIds(detail)).toEqual(card.ids);
  });

  test("a card opened on a linked comment near its start draws the whole thread and shows that comment", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const card = longCard(testInfo, "linked", LONG);
    const target = card.ids[2];
    // Another card whose own text links the long card's third comment.
    const stamp = ownStamp(testInfo);
    const fromKey = `e2e-long-thread-link-${stamp}`.toLowerCase();
    const [from] = workWrites([
      [
        "hylla_card_create",
        {
          card_id: fromKey,
          author: ORCH,
          column: "backlog",
          title: `Links a long thread ${stamp}`,
          body: "Read [the third comment](./ref/c3).",
          links: [{ key: "c3", target: { kind: "comment", node_id: target } }],
        },
      ],
    ]) as { node_id: string }[];
    made.push({ key: fromKey, id: from.node_id, title: "" });

    await page.goto(KANBAN_URL);
    const opener = await boardTile(page, from.node_id);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toHaveAttribute("data-card-id", from.node_id);
    const link = detail
      .getByRole("list", { name: "Links in this card" })
      .getByRole("link", { name: /^Comment by / });
    await expect(link).toBeVisible({ timeout: 15_000 });

    await watchThread(page, card.id, LONG, null);
    await link.click();
    await expect(detail).toHaveAttribute("data-card-id", card.id, {
      timeout: 15_000,
    });
    const seen = await watchedToEnd(page);
    expect(seen.timedOut, JSON.stringify(seen)).toBe(false);
    expect(seen.counts, "the row counts seen").toEqual([LONG]);

    const linked = rowsOf(detail).nth(2);
    await expect(linked).toHaveAttribute("data-entry-id", target);
    await expect(linked).toBeInViewport();
    expect(await rowIds(detail)).toEqual(card.ids);
  });
});
