import { BACKEND_URL } from "./backend";
import { clearCardDrafts } from "./board-drafts";
import { ORCH, ownCard } from "./board-own-card";
import { boardTile } from "./board-tile";
import { openPinnedBox } from "./card-box";
import {
  type APIRequestContext,
  expect,
  type Locator,
  type Page,
  type TestInfo,
  test,
} from "./protocol-capture";
import { workWrite } from "./work-writes";

/**
 * A CARD'S COMMENT BOX NEVER LOSES THE PERSON'S WORDS when the board's draft
 * and this device's box disagree, against the LIVE devserver. Words a choice
 * drops are set aside on this device and listed under the card's kept text,
 * to copy or discard; they outlive a reload.
 *
 * "Another device" is the board's own draft routes, called from the test as
 * a second device's app calls them. This page's box is the device's own copy.
 *
 * Each test makes its own card, so no other spec reads its drafts.
 */

const KANBAN_URL = "/kanban.html";
const KEPT = "Text kept from this card";
const FROM_BOARD =
  "The version that was saved on the board, set aside when you kept the text in the box.";
const FROM_BOX =
  "The text that was in the box, set aside when you took the other version.";
const CHANGED =
  "This draft changed on the other device. Your text is kept here.";
const REMOVED =
  "This draft was sent or removed on the other device. Your text is kept here.";
const ASKED = "Which margin?";

/** The long draft the developer wrote first, saved to the board. */
const MAIN = Array.from(
  { length: 10 },
  (_, i) =>
    `Part ${i + 1}: the board keeps this paragraph until the person sends it.`,
).join("\n");
/** The short words typed in this box without that draft under them. */
const ADDITION = "One more thing: check the margins too.";

interface Target {
  card_id: string;
  question_id?: string;
}

interface BoardDraft {
  text: string;
  version: string;
}

/** A card of this test's own, with no question unless asked. */
function makeCard(info: TestInfo, what: string, question = false) {
  const made = ownCard(info, what, {
    column: "backlog",
    title: "Draft asides",
    body: "Made by board-draft-asides.spec.ts.",
  });
  if (question)
    workWrite("hylla_question_ask", {
      card_id: made.key,
      author: ORCH,
      title: ASKED,
      body: "Say how wide the margin is.",
    });
  return made;
}

/** The board's draft for `target`, as any device reads it. */
async function draftOf(
  request: APIRequestContext,
  target: Target,
): Promise<BoardDraft | null> {
  const res = await request.post(`${BACKEND_URL}/draft_get`, { data: target });
  expect(res.ok(), `POST /draft_get → ${res.status()}`).toBe(true);
  return (await res.json()) as BoardDraft | null;
}

/** Another device saves `text` as the first draft for `target`. */
async function otherDeviceSaves(
  request: APIRequestContext,
  target: Target,
  text: string,
): Promise<void> {
  const res = await request.post(`${BACKEND_URL}/draft_save`, {
    data: { ...target, text, to: [], links: [] },
  });
  expect(res.ok(), `POST /draft_save → ${res.status()}`).toBe(true);
  const saved = (await res.json()) as { outcome: string };
  expect(saved.outcome, JSON.stringify(saved)).toBe("saved");
}

/** Another device sends or throws away the draft for `target`. */
async function otherDeviceClears(
  request: APIRequestContext,
  target: Target,
): Promise<void> {
  const draft = await draftOf(request, target);
  expect(draft, "a draft to clear").not.toBeNull();
  const res = await request.post(`${BACKEND_URL}/draft_clear`, {
    data: { ...target, base: draft?.version },
  });
  expect(res.ok(), `POST /draft_clear → ${res.status()}`).toBe(true);
  const done = (await res.json()) as { outcome: string };
  expect(done.outcome, JSON.stringify(done)).toBe("cleared");
}

/** Every record this test's device keeps, read from the devserver's store. */
async function deviceRecords(
  request: APIRequestContext,
  session: string,
): Promise<{ key: string; body: Record<string, unknown> }[]> {
  const res = await request.get(`${BACKEND_URL}/recovery`, {
    params: { session },
  });
  expect(res.ok(), `GET /recovery → ${res.status()}`).toBe(true);
  const loaded = (await res.json()) as {
    records: { key: string; body: Record<string, unknown> }[];
  };
  return loaded.records;
}

/** The words set aside on this device for `cardId`, as the store holds them. */
async function asidesOnDisk(
  request: APIRequestContext,
  session: string,
  cardId: string,
): Promise<{ text: unknown; from: unknown }[]> {
  const prefix = `aside/${encodeURIComponent(cardId)}/`;
  return (await deviceRecords(request, session))
    .filter(
      (r) =>
        r.key.startsWith(prefix) &&
        typeof r.body.text === "string" &&
        r.body.text !== "",
    )
    .map((r) => ({ text: r.body.text, from: r.body.from }));
}

/** The comment box's words, as this device's store holds them. */
async function commentOnDisk(
  request: APIRequestContext,
  session: string,
  cardId: string,
): Promise<unknown> {
  const key = `comment/${encodeURIComponent(cardId)}`;
  return (
    (await deviceRecords(request, session)).find((r) => r.key === key)?.body
      .text ?? null
  );
}

/**
 * Opens the card from the board as a person does, and opens its pinned box.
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

/** The page gone and back, as the app is after a relaunch; the card open again. */
async function reopen(page: Page, cardId: string): Promise<Locator> {
  await page.reload();
  return openCard(page, cardId, false);
}

function commentBox(detail: Locator): Locator {
  return detail.getByTestId("kanban-comment-form").locator("textarea");
}

function keptList(detail: Locator): Locator {
  return detail.getByRole("region", { name: KEPT });
}

async function shot(page: Page, info: TestInfo, name: string): Promise<void> {
  await page.screenshot({
    path: info.outputPath(`${name}-${info.project.name}.png`),
  });
}

/**
 * The developer's view: the board holds the long main draft, saved from
 * another device, and this box holds a short addition typed without it. The
 * box's own save is kept off the board while the other device saves, so the
 * box never read that draft; let through again, its save is refused and the
 * clash shows.
 */
async function clashOverAddition(
  page: Page,
  info: TestInfo,
  what: string,
): Promise<{ cardId: string; detail: Locator; box: Locator; clash: Locator }> {
  const card = makeCard(info, what);
  const target = { card_id: card.id };
  const detail = await openCard(page, card.id, true);
  const box = commentBox(detail);
  let held = 0;
  const isSave = (url: URL) => url.pathname === "/draft_save";
  await page.route(isSave, async (route) => {
    const request = route.request();
    const body =
      request.method() === "POST"
        ? (request.postDataJSON() as Target | null)
        : null;
    if (body?.card_id === card.id && body.question_id === undefined) {
      held += 1;
      await route.abort("failed");
      return;
    }
    await route.fallback();
  });
  await box.fill(ADDITION);
  await expect
    .poll(() => held, {
      message: "the box tried to save its words to the board",
      timeout: 15_000,
    })
    .toBeGreaterThan(0);
  await otherDeviceSaves(page.request, target, MAIN);
  await page.unroute(isSave);

  const clash = detail.getByTestId("draft-clash");
  await expect(clash).toBeVisible({ timeout: 15_000 });
  await expect(clash).toContainText(CHANGED);
  await expect(clash.locator("blockquote")).toHaveText(MAIN);
  await expect(box).toHaveValue(ADDITION);
  return { cardId: card.id, detail, box, clash };
}

test.describe("words a draft choice drops are kept on the card (live devserver)", () => {
  test("keep my text: the board's version is set aside, outlives a reload, and goes once discarded", async ({
    page,
    recoverySession,
  }, testInfo) => {
    const { cardId, detail, box, clash } = await clashOverAddition(
      page,
      testInfo,
      "asides-keep",
    );
    await clash.scrollIntoViewIfNeeded();
    await shot(page, testInfo, "clash-two-versions");

    await clash.getByRole("button", { name: "Keep my text" }).click();
    await expect(clash).toHaveCount(0);
    await expect(box).toHaveValue(ADDITION);
    const kept = keptList(detail);
    await expect(kept).toBeVisible();
    await expect(kept.getByRole("textbox")).toHaveCount(1);
    await expect(kept.getByRole("textbox")).toHaveValue(MAIN);
    await expect(kept.getByText(FROM_BOARD, { exact: true })).toBeVisible();
    await expect(
      kept.getByRole("button", { name: "Copy my text" }),
    ).toBeVisible();
    await expect
      .poll(
        async () => (await draftOf(page.request, { card_id: cardId }))?.text,
      )
      .toBe(ADDITION);
    await expect
      .poll(() => asidesOnDisk(page.request, recoverySession, cardId))
      .toEqual([{ text: MAIN, from: "board-version" }]);
    await kept.scrollIntoViewIfNeeded();
    await shot(page, testInfo, "aside-after-keep");

    // On the device's disk: the list is there after the page comes back.
    let again = await reopen(page, cardId);
    await expect(commentBox(again)).toHaveValue(ADDITION);
    await expect(keptList(again).getByRole("textbox")).toHaveValue(MAIN);
    await expect(
      keptList(again).getByText(FROM_BOARD, { exact: true }),
    ).toBeVisible();
    await expect(again.getByTestId("draft-clash")).toHaveCount(0);

    await keptList(again)
      .getByRole("button", { name: "Discard my text" })
      .click();
    await expect(keptList(again)).toHaveCount(0);
    await expect
      .poll(() => asidesOnDisk(page.request, recoverySession, cardId))
      .toEqual([]);
    again = await reopen(page, cardId);
    // The box shows its words first, so the store is read before the list is.
    await expect(commentBox(again)).toHaveValue(ADDITION);
    await expect(keptList(again)).toHaveCount(0);

    await clearCardDrafts(page.request, cardId);
  });

  test("use the other device's text: the box's words are set aside", async ({
    page,
    recoverySession,
  }, testInfo) => {
    const { cardId, detail, box, clash } = await clashOverAddition(
      page,
      testInfo,
      "asides-take",
    );

    await clash
      .getByRole("button", { name: "Use the other device's text" })
      .click();
    await expect(clash).toHaveCount(0);
    await expect(box).toHaveValue(MAIN);
    const kept = keptList(detail);
    await expect(kept.getByRole("textbox")).toHaveCount(1);
    await expect(kept.getByRole("textbox")).toHaveValue(ADDITION);
    await expect(kept.getByText(FROM_BOX, { exact: true })).toBeVisible();
    await expect(
      kept.getByRole("button", { name: "Copy my text" }),
    ).toBeVisible();
    await expect
      .poll(() => asidesOnDisk(page.request, recoverySession, cardId))
      .toEqual([{ text: ADDITION, from: "box-text" }]);
    expect((await draftOf(page.request, { card_id: cardId }))?.text).toBe(MAIN);
    await kept.scrollIntoViewIfNeeded();
    await shot(page, testInfo, "aside-after-take");

    await kept.getByRole("button", { name: "Discard my text" }).click();
    await expect(kept).toHaveCount(0);
    await expect
      .poll(() => asidesOnDisk(page.request, recoverySession, cardId))
      .toEqual([]);
    await clearCardDrafts(page.request, cardId);
  });

  test("a draft sent or removed on another device leaves the box's words in it, through a reload, until cleared here", async ({
    page,
    recoverySession,
  }, testInfo) => {
    const card = makeCard(testInfo, "asides-removed");
    const target = { card_id: card.id };
    const words = "Saved as the draft here, then sent from the phone.";
    let detail = await openCard(page, card.id, true);
    await commentBox(detail).fill(words);
    await expect
      .poll(async () => (await draftOf(page.request, target))?.text, {
        message: "the box's words reached the board",
        timeout: 15_000,
      })
      .toBe(words);
    await expect
      .poll(() => commentOnDisk(page.request, recoverySession, card.id))
      .toBe(words);

    await otherDeviceClears(page.request, target);

    let clash = detail.getByTestId("draft-clash");
    await expect(clash).toBeVisible({ timeout: 15_000 });
    await expect(clash).toContainText(REMOVED);
    await expect(commentBox(detail)).toHaveValue(words);
    await clash.scrollIntoViewIfNeeded();
    await shot(page, testInfo, "removed-elsewhere");

    detail = await reopen(page, card.id);
    clash = detail.getByTestId("draft-clash");
    await expect(clash).toBeVisible({ timeout: 15_000 });
    await expect(clash).toContainText(REMOVED);
    await expect(commentBox(detail)).toHaveValue(words);

    await clash.getByRole("button", { name: "Clear it here too" }).click();
    await expect(clash).toHaveCount(0);
    await expect(commentBox(detail)).toHaveValue("");
    const kept = keptList(detail);
    await expect(kept.getByRole("textbox")).toHaveValue(words);
    await expect(kept.getByText(FROM_BOX, { exact: true })).toBeVisible();
    await expect
      .poll(() => asidesOnDisk(page.request, recoverySession, card.id))
      .toEqual([{ text: words, from: "box-text" }]);
    expect(await draftOf(page.request, target)).toBeNull();

    await kept.getByRole("button", { name: "Discard my text" }).click();
    await expect(kept).toHaveCount(0);
    await expect
      .poll(() => asidesOnDisk(page.request, recoverySession, card.id))
      .toEqual([]);
  });

  test("a comment kept under an answer box is said, and shown on a press", async ({
    page,
    recoverySession,
  }, testInfo) => {
    const card = makeCard(testInfo, "asides-hidden", true);
    const comment = "A comment typed here and not sent yet.";
    let detail = await openCard(page, card.id, true);
    // A card with an open question opens on its answer box.
    await expect(
      detail.getByRole("textbox", { name: `Your reply to: ${ASKED}` }),
    ).toBeVisible();
    await detail.getByRole("button", { name: "Comment instead" }).click();
    await commentBox(detail).fill(comment);
    await expect
      .poll(() => commentOnDisk(page.request, recoverySession, card.id), {
        message: "the comment is kept on this device",
      })
      .toBe(comment);
    await expect
      .poll(
        async () => (await draftOf(page.request, { card_id: card.id }))?.text,
        {
          message: "the comment reached the board",
          timeout: 15_000,
        },
      )
      .toBe(comment);

    detail = await reopen(page, card.id);
    await expect(
      detail.getByRole("textbox", { name: `Your reply to: ${ASKED}` }),
    ).toBeVisible();
    await expect(detail.getByTestId("kanban-comment-form")).toHaveCount(0);
    const line = detail.getByTestId("kanban-unsent-comment");
    await expect(line).toBeVisible();
    await expect(line).toContainText(
      "You have an unsent comment on this card.",
    );
    await line.scrollIntoViewIfNeeded();
    await shot(page, testInfo, "unsent-comment-line");

    await line.getByRole("button", { name: "Show my comment" }).click();
    await expect(commentBox(detail)).toHaveValue(comment);
    await expect(line).toHaveCount(0);

    await clearCardDrafts(page.request, card.id);
  });
});
