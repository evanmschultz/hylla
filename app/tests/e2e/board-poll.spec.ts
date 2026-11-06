import { BACKEND_URL } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { expect, type Page, test } from "./protocol-capture";
import { seedProject } from "./seed-project";

/**
 * The open board polls its mark and reads the board's changes only when the
 * mark moved, against the LIVE devserver: an idle board costs a mark per
 * poll, and a write from elsewhere reaches the screen on the next poll.
 *
 * SEED CONTRACT — `fixtures/e2e-seed-board.json` writes one card per viewport
 * size keyed `e2e-poll-<seeded name>` (`seed-project.ts`), with no thread, so
 * each project deletes ITS OWN card and no other spec reads it.
 *
 * QUIET BOARD — an idle board can only be watched while nobody writes it, and
 * the rest of the suite writes the one shared board several times a second.
 * So this spec runs only in a run of its own (`playwright.quiet.config.ts`),
 * against a freshly seeded board. Its projects still delete their own cards
 * at their own times, so the idle check judges each board read by the mark
 * before it rather than assuming the mark stood still.
 */

const KANBAN_URL = "/kanban.html";

interface FreeCard {
  id: string;
  title: string;
  version: string;
}

async function pollCard(
  page: Page,
  project: string,
): Promise<FreeCard | undefined> {
  // `page.request` is not the page's own traffic, so it is not counted below.
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  const board = (await res.json()) as { free_cards: FreeCard[] };
  return board.free_cards.find((c) => c.id.endsWith(`/e2e-poll-${project}`));
}

type Traffic = Array<{ kind: "board" } | { kind: "mark"; mark: string | null }>;

/**
 * The page's board traffic, in the order it happened. A mark takes its place
 * as its response arrives and its value once the body is read, so a board
 * read the mark brought always comes after it.
 */
function boardTraffic(page: Page) {
  const events: Traffic = [];
  const reading: Promise<unknown>[] = [];
  // The page reads the board as changes since what it holds; the whole-board
  // read is the fallback the page no longer polls with, counted all the same.
  page.on("request", (req) => {
    const path = new URL(req.url()).pathname;
    if (path === "/kanban_board_since" || path === "/kanban_board")
      events.push({ kind: "board" });
  });
  page.on("response", (res) => {
    if (new URL(res.url()).pathname !== "/kanban_board_mark") return;
    const slot: { kind: "mark"; mark: string | null } = {
      kind: "mark",
      mark: null,
    };
    events.push(slot);
    reading.push(
      res.json().then(
        (body: { mark?: unknown }) => {
          if (typeof body?.mark === "string") slot.mark = body.mark;
        },
        () => undefined,
      ),
    );
  });
  return { events, settled: () => Promise.all(reading) };
}

/**
 * Reads the traffic as the reader runs: each poll reads the mark, and reads
 * the board only when the mark differs from the one at the last board read.
 * Returns the board reads that broke that, and how many polls found the mark
 * where the last read left it, the polls that must bring no read. Other
 * specs write to the same board meanwhile; that only moves the mark, and a
 * read after a moved mark is right.
 */
function readsWithoutCause(events: Traffic): {
  broke: string[];
  stillPolls: number;
} {
  let current: string | null = null;
  let lastRead: string | null | undefined;
  let stillPolls = 0;
  const broke: string[] = [];
  events.forEach((e, i) => {
    if (e.kind === "mark") {
      current = e.mark;
      if (lastRead !== undefined && current === lastRead) stillPolls += 1;
      return;
    }
    if (lastRead !== undefined && current === lastRead)
      broke.push(`board read ${i} after mark ${current}, unmoved`);
    lastRead = current;
  });
  return { broke, stillPolls };
}

test.describe("board polling (live devserver)", () => {
  test("an idle board polls its mark, and a write elsewhere shows on the next poll", async ({
    page,
  }, testInfo) => {
    const project = seedProject(testInfo);
    const errors = collectBrowserErrors(page);
    const card = await pollCard(page, project);
    if (card === undefined)
      throw new Error(
        `no poll card seeded for ${project}; the devserver runs without --seed-board`,
      );
    const { events: traffic, settled } = boardTraffic(page);

    await page.goto(KANBAN_URL);
    const shown = page.locator(`[data-board-card-id="${card.id}"]`);
    await expect(shown).toHaveCount(1, { timeout: 30_000 });

    // Idle: the mark polled about once a second, and the board read only
    // after a mark that moved. Judged poll by poll, so writes from other
    // specs running at the same time, which move the mark, are no fault;
    // watched until polls that found it unmoved have been seen, so the rule
    // is tested and not merely never met.
    const start = traffic.length;
    await page.waitForTimeout(3_000);
    await settled();
    expect(
      traffic.slice(start).filter((e) => e.kind === "mark").length,
      "the mark is polled about once a second",
    ).toBeGreaterThanOrEqual(2);
    await expect
      .poll(
        async () => {
          await settled();
          return readsWithoutCause(traffic).stillPolls;
        },
        {
          message:
            "polls that found the mark where the last read left it: the board never stopped moving for two seconds",
          timeout: 45_000,
        },
      )
      .toBeGreaterThanOrEqual(2);
    await settled();
    const { broke } = readsWithoutCause(traffic);
    expect(broke, JSON.stringify(traffic)).toEqual([]);

    // A write from elsewhere, as an agent's would be: not through this page.
    const before = traffic.length;
    const del = await page.request.post(`${BACKEND_URL}/card_delete`, {
      data: { card_id: card.id, card_version: card.version, thread: [] },
    });
    expect(del.ok(), `POST /card_delete → ${del.status()}`).toBe(true);
    await expect(shown).toHaveCount(0, { timeout: 5_000 });
    expect(
      traffic.slice(before).some((e) => e.kind === "board"),
      "the moved mark brought a board read",
    ).toBe(true);
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    await page.screenshot({
      path: testInfo.outputPath(`board-poll-after-write-${project}.png`),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
