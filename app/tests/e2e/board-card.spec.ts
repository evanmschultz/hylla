import { BACKEND_URL, backendRoute } from "./backend";
import { ORCH, ownCard } from "./board-own-card";
import { boardTile } from "./board-tile";
import { openCardHeader, openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import { expect, type Page, type TestInfo, test } from "./protocol-capture";
import { workWrite } from "./work-writes";

/**
 * A board card — tied to no run — answered from the kanban board against the
 * LIVE devserver. The phone app renders this same screen, so
 * every viewport project runs it.
 *
 * Each test makes its own card, with a question and a follow-up to it: a
 * question takes one answer, so a card answered once cannot be answered by a
 * repeat or a retry.
 */

const KANBAN_URL = "/kanban.html";
const FIRST = "Which name should the next release use?";
const FOLLOW = "Should the name also appear in the window title?";

/**
 * A card waiting on the person with two open questions: FIRST, then FOLLOW as
 * a follow-up to it. A card arriving in Waiting on you asks about itself, so
 * that question is answered first, leaving these two the open ones.
 */
async function mint(page: Page, info: TestInfo): Promise<string> {
  const card = ownCard(info, "board", {
    column: "waiting_on_human",
    title: "Release name",
    body: "The next build needs a name.\nIt shows in the About box and the release notes.",
  });
  const itself = (await readCard(page, card.id)).questions;
  expect(itself, "the card asks about itself on arrival").toHaveLength(1);
  workWrite("hylla_question_answer", {
    question_id: itself[0].id,
    author: "e2e-developer",
    body: "Asked below.",
  });
  const first = workWrite("hylla_question_ask", {
    card_id: card.key,
    author: ORCH,
    title: FIRST,
    body: `${FIRST}\nTwo options were short-listed: Fjord and Lagom.\nFjord matches the icon; Lagom matches the library.`,
  }) as { node_id: string };
  workWrite("hylla_question_answer", {
    question_id: first.node_id,
    author: ORCH,
    body: FOLLOW,
    follow_up: { title: FOLLOW },
  });
  return card.id;
}

interface Question {
  id: string;
  title: string | null;
  body: string;
  caused_by: string | null;
  answers: { author: string; body: string }[];
}

interface FreeCard {
  id: string;
  title: string;
  column: string;
  questions: Question[];
}

/** The card as the devserver reads it — the oracle the DOM is held to. */
async function readCard(page: Page, id: string): Promise<FreeCard> {
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  const board = (await res.json()) as { free_cards: FreeCard[] };
  const card = board.free_cards.find((c) => c.id === id);
  if (card === undefined) throw new Error(`card ${id} is not on the board`);
  return card;
}

test.describe("board card (live devserver)", () => {
  test("shows in its column, reads question-first, and takes an answer", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const id = await mint(page, testInfo);
    const card = await readCard(page, id);
    const first = card.questions.find((q) => q.title === FIRST);
    const follow = card.questions.find((q) => q.title === FOLLOW);
    if (first === undefined || follow === undefined)
      throw new Error(`a question and its follow-up: ${JSON.stringify(card)}`);
    expect(follow.caused_by, "the follow-up links back").toBe(first.id);
    expect(first.answers, "a fresh question holds no answer").toEqual([]);

    await page.goto(KANBAN_URL);
    const button = await boardTile(page, card.id, { column: card.column });
    await expect(button).toBeVisible({ timeout: 30_000 });
    // Never opened in this browser, so it is new.
    await expect(button).toHaveAccessibleName(
      `Open ${card.title}, 2 open questions, new`,
    );
    // Shown once, in its column, never again in a list of its own above the
    // columns (DL-531 item 1).
    await expect(page.locator(`[data-board-card-id="${card.id}"]`)).toHaveCount(
      1,
    );
    await expect(page.getByText(card.title, { exact: true })).toHaveCount(1);
    await expect(page.getByTestId("kanban-waiting")).toHaveCount(0);
    await page.screenshot({
      path: testInfo.outputPath(`board-card-board-${project}.png`),
    });

    // Keyboard, as a person without a pointer would.
    await button.focus();
    await page.keyboard.press("Enter");
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await expect(detail).toHaveAttribute("data-card-kind", "board");
    await expect(
      detail.getByRole("heading", { name: card.title, exact: true }),
    ).toBeVisible();
    // The column's declared words, never its id, in the header the person
    // opens (DL-605 item 3).
    expect(card.column).toBe("waiting_on_human");
    await openCardHeader(detail);
    await expect(detail).toContainText("In Waiting on you");
    // The state chip lists every declared column, other specs' own among
    // them, so its choices are left out: the card itself says no run words.
    await expect
      .poll(() =>
        detail.evaluate((d) => {
          const copy = d.cloneNode(true) as HTMLElement;
          for (const option of copy.querySelectorAll("option")) option.remove();
          return copy.textContent ?? "";
        }),
      )
      .not.toContain("Run ");

    const q1 = detail.getByRole("listitem", { name: FIRST });
    const q2 = detail.getByRole("listitem", { name: FOLLOW });
    // One box, pinned under the thread, folded until the person opens it.
    // With two open questions it takes none until a Reply picks one.
    const dock = detail.locator("[data-card-dock]");
    const box = dock.getByRole("textbox", { name: `Your reply to: ${FIRST}` });
    await expect(box).toBeHidden();
    await openPinnedBox(detail);
    await expect(detail.locator("[data-pick-question-hint]")).toBeVisible();
    await expect(detail.getByTestId("kanban-answer-form")).toHaveCount(0);
    await q1.getByRole("button", { name: "Reply" }).click();
    await expect(box).toBeVisible();
    await expect(detail.locator("[data-pick-question-hint]")).toHaveCount(0);
    await expect(detail.getByRole("textbox")).toHaveCount(1);
    await expect(q1.getByTestId("kanban-replying-here")).toBeVisible();
    await expect(q2.getByRole("button", { name: "Reply" })).toBeVisible();

    // The rest of the question waits until asked for.
    const more = q1.getByText("Two options were short-listed", {
      exact: false,
    });
    await expect(more).toBeHidden();
    await q1.getByRole("button", { name: /^Show full question/ }).click();
    await expect(more).toBeVisible();

    // A follow-up links back to its original.
    await q2.getByRole("link", { name: FIRST }).click();
    await expect(q1).toBeFocused();

    const bodyOverflows = await page.evaluate(() => {
      const el = document.scrollingElement ?? document.documentElement;
      return el.scrollWidth > el.clientWidth + 1;
    });
    expect(bodyOverflows, "no horizontal page scroll").toBe(false);
    expect(
      await detail.evaluate((el) => el.scrollWidth > el.clientWidth + 1),
      "the card fits its width",
    ).toBe(false);
    await page.screenshot({
      path: testInfo.outputPath(`board-card-open-${project}.png`),
    });

    // The box stays in view however far the thread scrolls.
    const body = detail.getByTestId("kanban-card-body");
    await body.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    await expect(box).toBeInViewport();
    await body.evaluate((el) => {
      el.scrollTop = 0;
    });
    await expect(box).toBeInViewport();

    await box.fill("Fjord");
    await dock.getByRole("button", { name: "Send reply" }).click();

    const status = detail.getByTestId("kanban-answer-status");
    await expect(status).toHaveText("Reply saved.");
    await expect(q1).toContainText("Closed");
    await expect(q1.getByRole("list", { name: "Replies" })).toContainText(
      "Fjord",
    );
    // Replying to the original leaves its follow-up open, and the box moves
    // on to it.
    await expect(
      dock.getByRole("textbox", { name: `Your reply to: ${FOLLOW}` }),
    ).toBeVisible();
    await expect(page.locator('[role="alert"]')).toHaveCount(0);

    const after = await readCard(page, id);
    const answersTo = (id: string) =>
      after.questions.find((q) => q.id === id)?.answers;
    expect(answersTo(first.id)).toEqual([
      expect.objectContaining({ author: "developer", body: "Fjord" }),
    ]);
    expect(answersTo(follow.id)).toEqual([]);

    await page.screenshot({
      path: testInfo.outputPath(`board-card-answered-${project}.png`),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);

    await page.keyboard.press("Escape");
    await expect(detail).toBeHidden();
    await expect(button).toBeFocused();
    await expect(button).toHaveAccessibleName(
      `Open ${card.title}, 1 open question`,
    );
  });

  test("a refused answer shows the server's reason and keeps the text", async ({
    page,
  }, testInfo) => {
    const card = await readCard(page, await mint(page, testInfo));
    await page.goto(KANBAN_URL);
    const button = await boardTile(page, card.id, { column: card.column });
    await expect(button).toBeVisible({ timeout: 30_000 });
    await button.click();

    // The REAL server refuses: the request is re-aimed at a question that does
    // not exist, so the reason shown is the devserver's own bytes.
    await page.route(backendRoute("/card_answer"), async (route) => {
      const sent = route.request().postDataJSON() as Record<string, string>;
      await route.continue({
        postData: JSON.stringify({
          ...sent,
          question_id: "hylla.work@main/question/e2e-no-such-question",
        }),
      });
    });

    const detail = page.getByTestId("kanban-card-detail");
    const q2 = detail.getByRole("listitem", { name: FOLLOW });
    // With two open questions the box takes none: the follow-up's Reply.
    await openPinnedBox(detail);
    await q2.getByRole("button", { name: "Reply" }).click();
    const dock = detail.locator("[data-card-dock]");
    const box = dock.getByRole("textbox", { name: `Your reply to: ${FOLLOW}` });
    await expect(box).toBeFocused();
    await box.fill("Yes");
    await dock.getByRole("button", { name: "Send reply" }).click();

    const alert = dock.getByRole("alert");
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(alert).toContainText("e2e-no-such-question");
    // The server's sentence, not the transport's envelope.
    await expect(alert).not.toContainText("/card_answer");
    await expect(box).toHaveValue("Yes");
    await page.screenshot({
      path: testInfo.outputPath(
        `board-card-refused-${testInfo.project.name}.png`,
      ),
    });
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });
});
