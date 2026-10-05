import { expect, type Page, test } from "@playwright/test";
import { BACKEND_URL } from "./backend";
import { collectBrowserErrors } from "./console-collectors";

/**
 * The open board polls its mark and reads the whole board only when the mark
 * moved, against the LIVE devserver: an idle board costs a mark per second,
 * and a write from elsewhere reaches the screen on the next poll.
 *
 * SEED CONTRACT — `fixtures/e2e-seed-board.json` writes one card per viewport
 * project keyed `e2e-poll-<project>`, with no thread, so each project deletes
 * ITS OWN card and no other spec reads it. Other specs write to the same
 * board meanwhile, so the idle check counts the marks that moved rather than
 * assuming none did.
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

/** The page's board traffic, in the order it happened. */
function boardTraffic(page: Page) {
  const events: Array<{ kind: "board" } | { kind: "mark"; mark: string }> = [];
  page.on("request", (req) => {
    if (new URL(req.url()).pathname === "/kanban_board")
      events.push({ kind: "board" });
  });
  page.on("response", async (res) => {
    if (new URL(res.url()).pathname !== "/kanban_board_mark") return;
    const body = (await res.json().catch(() => null)) as {
      mark?: string;
    } | null;
    if (typeof body?.mark === "string")
      events.push({ kind: "mark", mark: body.mark });
  });
  return events;
}

test.describe("board polling (live devserver)", () => {
  test("an idle board polls its mark, and a write elsewhere shows on the next poll", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const card = await pollCard(page, project);
    if (card === undefined)
      throw new Error(
        `no poll card seeded for ${project}; the devserver runs without --seed-board`,
      );
    const traffic = boardTraffic(page);

    await page.goto(KANBAN_URL);
    const shown = page.locator(`[data-board-card-id="${card.id}"]`);
    await expect(shown).toHaveCount(1, { timeout: 30_000 });

    // Idle: several polls of the mark, and a board read only where it moved.
    const start = traffic.length;
    await page.waitForTimeout(5_000);
    const idle = traffic.slice(start);
    const marks = idle.flatMap((e) => (e.kind === "mark" ? [e.mark] : []));
    const boards = idle.filter((e) => e.kind === "board").length;
    const moved = marks.filter((m, i) => i > 0 && m !== marks[i - 1]).length;
    expect(
      marks.length,
      "the mark is polled about once a second",
    ).toBeGreaterThanOrEqual(3);
    expect(
      boards,
      `board reads while idle (${boards}) exceed the marks that moved (${moved}): ${JSON.stringify(idle)}`,
    ).toBeLessThanOrEqual(moved + 1);
    expect(boards, "fewer board reads than polls").toBeLessThan(marks.length);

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
