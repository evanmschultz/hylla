import type { Locator, Page, Route, TestInfo } from "@playwright/test";
import { transitionsDone } from "./a11y-ipc";
import { backendRoute } from "./backend";
import { ORCH, type OwnCard, ownCard } from "./board-own-card";
import { boardTile } from "./board-tile";
import { picture } from "./picture";
import { expect, test } from "./strict-page";
import { workWrite, workWrites } from "./work-writes";

/**
 * An open card always shows its true state, against the LIVE devserver. A
 * thread that could not be read says so, with Try again. One whose two reads
 * are both still on their way says it waits, and starts no more. A card that
 * leaves the board while open is read again and shows what that read found.
 *
 * Each test makes its own card: an archived or deleted card is not there for
 * a repeat or a retry. Every outside change is made as an orchestrator makes
 * it, through `hylla serve` on the same work graph.
 */

const KANBAN_URL = "/kanban.html";
const FIRST_NOTE = "The first note on this card.";
const LATE_NOTE = "Written just before the archive.";
const SECOND_NOTE = "Written while the card is open.";
const THIRD_NOTE = "Written while one read is held.";
const LAST_NOTE = "Written while both reads are held.";
/** What the devserver says when this test makes the card's read fail. */
const REASON = "The work graph is busy.";
/**
 * The http transport's deadline (`HTTP_TIMEOUT_MS` in
 * `src/lib/hylla/transport.ts`): a read held past it is given up, and its
 * place frees.
 */
const HTTP_DEADLINE_MS = 10_000;

/** A card of this test's own, with one comment on it. */
function cardWithNote(info: TestInfo, what: string): OwnCard {
  const card = ownCard(info, `open-card-${what}`, {
    column: "backlog",
    title: "Open card",
    body: "Made by board-open-card.spec.ts.",
  });
  workWrite("hylla_card_comment", {
    card_key: card.key,
    author: ORCH,
    body: FIRST_NOTE,
  });
  return card;
}

/** Opens `card` from the board and returns its panel. */
async function openPanel(page: Page, card: OwnCard): Promise<Locator> {
  await page.goto(KANBAN_URL);
  const opener = await boardTile(page, card.id);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toHaveAttribute("data-card-id", card.id);
  return detail;
}

/** Keeps the card open when the board asks about it leaving. */
async function keepOpen(page: Page): Promise<void> {
  const ask = page.getByRole("alertdialog", {
    name: "This card is no longer on the board",
  });
  await expect(ask).toBeVisible({ timeout: 15_000 });
  await ask.getByRole("button", { name: "Keep it open" }).click();
  await expect(ask).toBeHidden();
}

/**
 * Pictures of the open card's panel in the light and the dark look. The
 * board paints its look once, as it loads, and a reload would lose the state
 * on show, so the page's own painter runs again after each switch.
 */
async function panelPictures(
  page: Page,
  detail: Locator,
  info: TestInfo,
  what: string,
): Promise<void> {
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    await page.evaluate(async () => {
      const { paintStoredTheme } = (await import(
        "/src/modules/theme/fastPath.ts" as string
      )) as { paintStoredTheme: (root: HTMLElement) => unknown };
      paintStoredTheme(document.documentElement);
    });
    await expect(page.locator("html")).toHaveClass(
      new RegExp(`(^|\\s)${scheme}(\\s|$)`),
    );
    await transitionsDone(page);
    const name = `${what}-${scheme}-${info.project.name}`;
    const path = info.outputPath(`${name}.png`);
    await detail.screenshot({ path });
    await info.attach(name, { path, contentType: "image/png" });
  }
}

/** What one whole read of the card found: archived, or no card at all. */
type OffRead = "archived" | "none";

/**
 * Every whole read of card `id` the page gets back once the card is off the
 * board, so a test knows the panel shows a read made after it left.
 */
function offBoardReads(page: Page, id: string): OffRead[] {
  const found: OffRead[] = [];
  page.on("response", async (response) => {
    const url = new URL(response.url());
    if (
      !backendRoute("/kanban_card\\?").test(response.url()) ||
      url.searchParams.get("id") !== id ||
      !response.ok()
    )
      return;
    const read = (await response.json().catch(() => null)) as {
      free_card?: { archived?: boolean } | null;
    } | null;
    if (read === null) return;
    if (read.free_card == null) found.push("none");
    else if (read.free_card.archived === true) found.push("archived");
  });
  return found;
}

/**
 * The page's board polls, counted: each mark answered, and when each read of
 * the changes since was sent (ms since the epoch), so a test knows a change
 * it wrote has been read by a poll sent after the write.
 */
function boardPolls(page: Page): { marks: number; since: number[] } {
  const polls = { marks: 0, since: [] as number[] };
  page.on("response", (response) => {
    if (!backendRoute().test(response.url())) return;
    const path = new URL(response.url()).pathname;
    if (path === "/kanban_board_mark") polls.marks += 1;
    else if (path === "/kanban_board_since")
      polls.since.push(response.request().timing().startTime);
  });
  return polls;
}

/** Answers a held request with what the devserver says now. */
async function answer(route: Route): Promise<void> {
  const response = await route.fetch();
  await route.fulfill({ response });
}

/** The card's key, version and every entry on it, read as an orchestrator. */
function threadOf(key: string): { version: string; thread: string[] } {
  const read = workWrite("hylla_card_get", { card_id: key }) as {
    version: string;
    comments: { node_id: string }[];
    outcomes: { node_id: string }[];
    questions: { node_id: string; answers: { node_id: string }[] }[];
  };
  return {
    version: read.version,
    thread: [
      ...read.comments.map((c) => c.node_id),
      ...read.outcomes.map((o) => o.node_id),
      ...read.questions.flatMap((q) => [
        q.node_id,
        ...q.answers.map((a) => a.node_id),
      ]),
    ],
  };
}

test.describe("an open card shows its true state (live devserver)", () => {
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("a failed thread read is said in the open card, and Try again reads it", async ({
    page,
    browserErrors,
  }, testInfo) => {
    // The browser logs the failed read this test makes; nothing else passes.
    browserErrors.expect(/status of 503 \(Service Unavailable\)$/);
    const card = cardWithNote(testInfo, "failed");
    // Only this card's whole read fails, while `failing` holds.
    let failing = true;
    await page.route(backendRoute("/kanban_card\\?"), async (route) => {
      const id = new URL(route.request().url()).searchParams.get("id");
      if (!failing || id !== card.id) return route.fallback();
      // The devserver stamps CORS itself; a fulfilled answer must too, or
      // the browser refuses it before the page sees the status.
      return route.fulfill({
        status: 503,
        headers: {
          "content-type": "text/plain",
          "access-control-allow-origin": "*",
        },
        body: REASON,
      });
    });

    const detail = await openPanel(page, card);
    const failed = detail.getByTestId("kanban-card-thread-error");
    await expect(failed).toBeVisible({ timeout: 15_000 });
    await expect(failed).toHaveAttribute("role", "alert");
    await expect(failed).toContainText("Thread unavailable");
    await expect(failed).toContainText(REASON);
    await expect(failed).toContainText("— retrying…");
    const again = failed.getByRole("button", { name: "Try again" });
    await expect(again).toBeVisible();
    // A failed read is never said as a read still on its way.
    await expect(detail.getByTestId("kanban-thread-loading")).toHaveCount(0);
    await expect(detail.getByText(FIRST_NOTE)).toHaveCount(0);
    await panelPictures(page, detail, testInfo, "thread-failed");

    failing = false;
    await again.click();
    await expect(detail.getByText(FIRST_NOTE)).toBeVisible({
      timeout: 15_000,
    });
    await expect(failed).toHaveCount(0);
    await expect(detail.getByTestId("kanban-thread-loading")).toHaveCount(0);
  });

  test("an open card whose two reads are both held says it still waits, and starts no more", async ({
    page,
  }, testInfo) => {
    const card = cardWithNote(testInfo, "waits");
    // Every read of this card after the first is held at the route, unanswered.
    const held: Route[] = [];
    let asked = 0;
    let holding = false;
    let firstHeldAt = 0;
    await page.route(backendRoute("/kanban_card\\?"), async (route) => {
      const id = new URL(route.request().url()).searchParams.get("id");
      if (!holding || id !== card.id) return route.fallback();
      asked += 1;
      if (asked === 1) firstHeldAt = Date.now();
      held.push(route);
    });
    const polls = boardPolls(page);
    const comment = (body: string) =>
      workWrite("hylla_card_comment", {
        card_key: card.key,
        author: ORCH,
        body,
      });
    const answerOne = async () => {
      const route = held.shift();
      if (route === undefined) throw new Error("No card read is held.");
      await answer(route);
    };
    const answerAll = async () => {
      for (const route of held.splice(0)) await answer(route);
    };

    const detail = await openPanel(page, card);
    await expect(detail.getByText(FIRST_NOTE)).toBeVisible({
      timeout: 15_000,
    });
    holding = true;
    try {
      // Each change is seen on a poll, and the poll asks a card read.
      comment(SECOND_NOTE);
      await expect.poll(() => asked, { timeout: 15_000 }).toBe(1);
      comment(THIRD_NOTE);
      await expect.poll(() => asked, { timeout: 5_000 }).toBe(2);
      // Both places are taken: a third change is seen, and nothing starts.
      comment(LAST_NOTE);
      const written = Date.now();
      await expect
        .poll(() => polls.since.some((sent) => sent >= written), {
          message: "a read of the board's changes sent after the last write",
          timeout: 5_000,
        })
        .toBe(true);
      const marksSeen = polls.marks;

      const waiting = detail.getByTestId("kanban-card-thread-error");
      await expect(waiting).toBeVisible({ timeout: 5_000 });
      await expect(waiting).toHaveAttribute("role", "status");
      await expect(waiting).toContainText(
        "Still waiting for the latest version",
      );
      await expect(waiting).toContainText("The board has not answered yet.");
      await expect(
        waiting.getByRole("button", { name: "Try again" }),
      ).toHaveCount(0);
      // The thread last read stays shown.
      await expect(detail.getByText(FIRST_NOTE)).toBeVisible();
      await picture(page, testInfo, "still-waiting");

      await expect
        .poll(() => polls.marks, {
          message: "three polls after the last change was read",
          timeout: 5_000,
        })
        .toBeGreaterThanOrEqual(marksSeen + 3);
      expect(asked, "card reads asked while both are held").toBe(2);
      expect(
        Date.now() - firstHeldAt,
        "the first held read is still inside the transport's deadline",
      ).toBeLessThan(HTTP_DEADLINE_MS - 1_000);

      // One place frees: the one read owed starts, and is held.
      await answerOne();
      await expect.poll(() => asked, { timeout: 5_000 }).toBe(3);
      expect(held).toHaveLength(2);
      const marksThen = polls.marks;
      await expect
        .poll(() => polls.marks, { timeout: 5_000 })
        .toBeGreaterThan(marksThen);
      expect(asked, "card reads asked after one place freed").toBe(3);

      await answerAll();
    } finally {
      holding = false;
      // A read the page gave up at its deadline can no longer be answered.
      for (const route of held.splice(0))
        await answer(route).catch(() => undefined);
    }
    await expect(detail.getByTestId("kanban-card-thread-error")).toHaveCount(
      0,
      { timeout: 15_000 },
    );
    await expect(detail.getByText(LAST_NOTE)).toBeVisible({ timeout: 15_000 });
  });

  test("a card archived while open is read again and shows what came in", async ({
    page,
  }, testInfo) => {
    const card = cardWithNote(testInfo, "archived");
    const reads = offBoardReads(page, card.id);
    const detail = await openPanel(page, card);
    await expect(detail.getByText(FIRST_NOTE)).toBeVisible({
      timeout: 15_000,
    });

    // One session, in this order: the comment lands, then the archive.
    workWrites([
      [
        "hylla_card_comment",
        { card_key: card.key, author: ORCH, body: LATE_NOTE },
      ],
      ["hylla_card_archive", { card_key: card.key, author: ORCH }],
    ]);
    await keepOpen(page);

    const gone = detail.getByTestId("kanban-card-gone");
    await expect(gone).toBeVisible();
    await expect(gone).toContainText("This card is no longer on the board.");
    await expect(gone).toContainText("Someone archived or deleted it.");
    // The card is read again after it left, and shows the comment written
    // just before.
    await expect.poll(() => reads, { timeout: 15_000 }).toContain("archived");
    await expect(detail.getByText(LATE_NOTE)).toBeVisible({ timeout: 15_000 });
    await expect(detail.getByText(FIRST_NOTE)).toBeVisible();
    await panelPictures(page, detail, testInfo, "card-archived");
  });

  test("a card deleted while open says deleted", async ({ page }, testInfo) => {
    const card = cardWithNote(testInfo, "deleted");
    const reads = offBoardReads(page, card.id);
    const detail = await openPanel(page, card);
    await expect(detail.getByText(FIRST_NOTE)).toBeVisible({
      timeout: 15_000,
    });

    const { version, thread } = threadOf(card.key);
    workWrites([
      ["hylla_card_delete", { card_key: card.key, version, thread }],
    ]);
    await keepOpen(page);

    const gone = detail.getByTestId("kanban-card-gone");
    await expect(gone).toBeVisible();
    await expect(gone).toContainText("This card is no longer on the board.");
    // Said only once the read after it left finds no card.
    await expect.poll(() => reads, { timeout: 15_000 }).toContain("none");
    await expect(gone).toContainText("Someone deleted it.", {
      timeout: 15_000,
    });
    await expect(gone).not.toContainText("archived");
    // What it held stays shown.
    await expect(detail.getByText(FIRST_NOTE)).toBeVisible();
    await panelPictures(page, detail, testInfo, "card-deleted");
  });
});
