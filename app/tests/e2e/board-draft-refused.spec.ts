import { BACKEND_URL } from "./backend";
import { clearCardDrafts } from "./board-drafts";
import { ownCard } from "./board-own-card";
import { boardTile, wholeColumnDrawn } from "./board-tile";
import { openPinnedBox } from "./card-box";
import { picture } from "./picture";
import {
  type APIRequestContext,
  expect,
  type Locator,
  type Page,
  type Request,
  test,
} from "./protocol-capture";

/**
 * THE PERSON'S TEXT IS NEVER CUT BY THE SIZE LIMIT, AND A DRAFT THE BOARD
 * REFUSES SAYS WHY AND IS KEPT, against the LIVE devserver.
 *
 * The board takes the person's draft and comment whole, however long: the
 * declared body limit (20,000 characters) bounds every other author only.
 *
 * A draft save the board refuses is answered `refused`, with a kind and the
 * sentence the person reads. The one refusal a person can cause from the
 * page is a comment typed on a run's step card: such a card has no board
 * column, so the board keeps no draft for it. Nothing on the page turns a
 * run's card into a board card, so the person's way out is to empty the box.
 * Nothing is sent on that card: the seeded run cards carry no thread, and
 * `kanban.spec.ts` holds them to that.
 *
 * The long text goes on a card of the test's own. The run card is shared by
 * every test, but a refused save writes nothing on the board, and the box's
 * device copy is this context's own (`recovery-session.ts`).
 */

const KANBAN_URL = "/kanban.html";

/** The declared body limit every author but the person is held to. */
const BODY_LIMIT = 20_000;

/** How the long text starts and ends, so a cut is seen at either end. */
const START = "Start of a long comment, kept whole.";
const END = "End of the long comment, after every line.";

/** About 25,000 characters of the person's own words. */
const LONG = [
  START,
  ...Array.from(
    { length: 400 },
    (_, i) =>
      `Line ${String(i + 1).padStart(3, "0")}: the person's own words, never cut by the size limit.`,
  ),
  END,
].join("\n");

/**
 * The words the board says for a draft on a run's card
 * (`DraftRefusalKind::RunCard` in `hylla_fe_api::drafts`).
 */
const RUN_CARD_REFUSED =
  "This card belongs to a workflow run, so the board keeps no draft for it. Your text is kept here.";

/** What is typed on the run's card. */
const WORDS = "A note on this step, typed where the board keeps no draft.";

/**
 * How long a refused save must stay the last one: three typing pauses and
 * one retry of a save the board did not answer (`SAVE_AFTER_MS` and
 * `RETRY_AFTER_MS` in `boardDraft.tsx`). No event marks that nothing came,
 * so this is the one wait on the clock.
 */
const QUIET_MS = 3 * 600 + 3000;

/** A text's length, how it starts and ends, and whether it is `LONG` whole. */
function shape(text: string | null | undefined) {
  if (text === null || text === undefined) return null;
  return {
    length: text.length,
    start: text.slice(0, START.length),
    end: text.slice(-END.length),
    whole: text === LONG,
  };
}

/** The board's draft for `target`, as any device reads it. */
async function draftOf(
  request: APIRequestContext,
  target: { card_id: string },
): Promise<{ text: string } | null> {
  const res = await request.post(`${BACKEND_URL}/draft_get`, { data: target });
  expect(res.ok(), `POST /draft_get → ${res.status()}`).toBe(true);
  return (await res.json()) as { text: string } | null;
}

/** The comments on board card `id`, as the board holds them now. */
async function commentsOf(
  request: APIRequestContext,
  id: string,
): Promise<{ body: string }[]> {
  const res = await request.get(
    `${BACKEND_URL}/kanban_card?id=${encodeURIComponent(id)}`,
  );
  expect(res.ok(), `GET /kanban_card → ${res.status()}`).toBe(true);
  const read = (await res.json()) as {
    free_card: { comments: { body: string }[] } | null;
  };
  if (read.free_card === null)
    throw new Error(`card ${id} is not on the board`);
  return read.free_card.comments;
}

/** The comment box's words, as this device's store holds them. */
async function commentOnDisk(
  request: APIRequestContext,
  session: string,
  cardId: string,
): Promise<string | null> {
  const res = await request.get(`${BACKEND_URL}/recovery`, {
    params: { session },
  });
  expect(res.ok(), `GET /recovery → ${res.status()}`).toBe(true);
  const loaded = (await res.json()) as {
    records: { key: string; body: Record<string, unknown> }[];
  };
  const key = `comment/${encodeURIComponent(cardId)}`;
  const text = loaded.records.find((r) => r.key === key)?.body.text;
  return typeof text === "string" ? text : null;
}

/**
 * Opens board card `cardId` as a person does, and opens its pinned box.
 * `fresh` loads the board first; otherwise the page was just reloaded.
 */
async function openCard(
  page: Page,
  cardId: string,
  fresh: boolean,
): Promise<Locator> {
  if (fresh) await page.goto(KANBAN_URL);
  const opener = await boardTile(page, cardId);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toHaveAttribute("data-card-id", cardId);
  await openPinnedBox(detail);
  return detail;
}

/**
 * Opens a done step of a completed seeded run, through the run selector, as
 * a person does, and opens its pinned box.
 */
async function openRunCard(
  page: Page,
): Promise<{ cardId: string; detail: Locator }> {
  await page.goto(KANBAN_URL);
  await expect(page.getByTestId("kanban-run-select")).toBeVisible({
    timeout: 30_000,
  });
  await page.getByTestId("kanban-run-select").click();
  await page
    .locator('[role="option"][data-run-status="completed"]')
    .first()
    .click();
  await expect(
    page.locator('[data-slot="badge"][data-run-status="completed"]'),
  ).toBeVisible();
  // A run's steps come after a column's board cards, so in a long column they
  // are drawn only once the column is scrolled to its end.
  await wholeColumnDrawn(page, "done");
  const tile = page.locator('[data-column="done"] [data-step-key]').first();
  await expect(tile).toBeVisible();
  const cardId = await tile.getAttribute("data-card-id");
  if (cardId === null) throw new Error("the run's tile carries no card id");
  await tile.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toHaveAttribute("data-card-id", cardId);
  await openPinnedBox(detail);
  return { cardId, detail };
}

function commentBox(detail: Locator): Locator {
  return detail.getByTestId("kanban-comment-form").locator("textarea");
}

/**
 * Opens a run's step card, types `WORDS` in its box, and waits for the
 * board's refusal of the draft save. `saves` counts the page's draft saves
 * for that card from before the typing.
 */
async function refusedOnRunCard(page: Page): Promise<{
  cardId: string;
  detail: Locator;
  box: Locator;
  notice: Locator;
  saves: () => number;
}> {
  const { cardId, detail } = await openRunCard(page);
  // The page's draft saves for this card; the body is read only once the
  // route is known to carry JSON.
  const isSave = (request: Request): boolean =>
    request.method() === "POST" &&
    new URL(request.url()).pathname === "/draft_save" &&
    (request.postDataJSON() as { card_id?: string } | null)?.card_id === cardId;
  let saves = 0;
  page.on("request", (request) => {
    if (isSave(request)) saves += 1;
  });
  const refused = page.waitForResponse((r) => isSave(r.request()));
  const box = commentBox(detail);
  await box.fill(WORDS);
  const answer = await (await refused).json();
  expect(answer, "the board answers the save refused").toMatchObject({
    outcome: "refused",
    kind: "run_card",
    message: RUN_CARD_REFUSED,
  });
  const notice = detail.getByTestId("draft-refused");
  return { cardId, detail, box, notice, saves: () => saves };
}

/**
 * Turns on the dark look. The board paints its look once, as it loads, and
 * a reload would lose the state on show, so the page's own painter runs
 * again after the switch.
 */
async function darkLook(page: Page): Promise<void> {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.evaluate(async () => {
    const { paintStoredTheme } = (await import(
      "/src/modules/theme/fastPath.ts" as string
    )) as { paintStoredTheme: (root: HTMLElement) => unknown };
    paintStoredTheme(document.documentElement);
  });
  await expect(page.locator("html")).toHaveClass(/(^|\s)dark(\s|$)/);
}

test.describe("the person's draft is kept whole, or says why not (live devserver)", () => {
  test("a long text of the person's is kept whole", async ({
    page,
    recoverySession,
  }, testInfo) => {
    test.setTimeout(120_000);
    expect(LONG.length, "the text is over the declared limit").toBeGreaterThan(
      BODY_LIMIT,
    );
    const card = ownCard(testInfo, "draft-long", {
      column: "backlog",
      title: "Long draft",
      body: "Made by board-draft-refused.spec.ts.",
    });
    const target = { card_id: card.id };
    const whole = shape(LONG);

    let detail = await openCard(page, card.id, true);
    await commentBox(detail).fill(LONG);
    await expect
      .poll(async () => shape((await draftOf(page.request, target))?.text), {
        message: "the board holds the long draft whole",
        timeout: 15_000,
      })
      .toEqual(whole);
    await expect(detail.getByTestId("draft-refused")).toHaveCount(0);
    await expect(detail.getByTestId("draft-unsaved")).toHaveCount(0);
    await expect
      .poll(
        async () =>
          shape(await commentOnDisk(page.request, recoverySession, card.id)),
        { message: "this device keeps the long draft whole" },
      )
      .toEqual(whole);

    await page.reload();
    detail = await openCard(page, card.id, false);
    await expect
      .poll(async () => shape(await commentBox(detail).inputValue()), {
        message: "the box holds the long draft whole after a reload",
      })
      .toEqual(whole);

    const form = detail.getByTestId("kanban-comment-form");
    await form
      .getByRole("button", { name: "Send comment", exact: true })
      .click();
    await expect(detail.getByTestId("kanban-answer-status")).toHaveText(
      "Comment saved.",
      { timeout: 15_000 },
    );
    await expect
      .poll(
        async () =>
          (await commentsOf(page.request, card.id))
            .map((c) => shape(c.body))
            .filter((s) => s?.start === START),
        { message: "the thread holds the long comment whole" },
      )
      .toEqual([whole]);
    const entry = detail
      .getByRole("region", { name: /^Comments/ })
      .locator("[data-entry-id]")
      .filter({ hasText: START });
    await expect(entry).toHaveCount(1, { timeout: 15_000 });
    await expect(entry).toContainText(END);
    await expect(commentBox(detail)).toHaveValue("");
    await expect
      .poll(async () => draftOf(page.request, target), {
        message: "the sent draft is gone from the board",
      })
      .toBeNull();

    await clearCardDrafts(page.request, card.id);
  });

  test("a draft the board refuses says why, is kept, is not retried, and goes once the box is emptied", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const { cardId, detail, box, notice, saves } = await refusedOnRunCard(page);

    await expect(notice).toBeVisible();
    await expect(notice).toHaveText(RUN_CARD_REFUSED);
    await expect(box).toHaveValue(WORDS);
    await expect(detail.getByTestId("draft-unsaved")).toHaveCount(0);
    expect(
      await draftOf(page.request, { card_id: cardId }),
      "nothing was written on the board",
    ).toBeNull();
    await notice.scrollIntoViewIfNeeded();
    await picture(page, testInfo, "draft-refused");

    const after = saves();
    await page.waitForTimeout(QUIET_MS);
    expect(saves(), "the refused save is not tried again").toBe(after);
    await expect(notice).toHaveText(RUN_CARD_REFUSED);
    await expect(box).toHaveValue(WORDS);

    // The person's way out: the words go, and the notice with them.
    await box.fill("");
    await expect(notice).toHaveCount(0);
    await expect(box).toHaveValue("");
    await expect(detail.getByTestId("draft-unsaved")).toHaveCount(0);
    expect(await draftOf(page.request, { card_id: cardId })).toBeNull();
  });

  test("a draft the board refuses says why in the dark look", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const { box, notice } = await refusedOnRunCard(page);
    await darkLook(page);
    await expect(notice).toBeVisible();
    await expect(notice).toHaveText(RUN_CARD_REFUSED);
    await notice.scrollIntoViewIfNeeded();
    await picture(page, testInfo, "draft-refused-dark");

    // The words go, so this device keeps no copy of them.
    await box.fill("");
    await expect(notice).toHaveCount(0);
  });
});
