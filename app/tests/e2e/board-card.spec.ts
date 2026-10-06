import { expect, type Page, test } from "@playwright/test";
import { BACKEND_URL, backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";

/**
 * A board card — tied to no run — answered from the kanban board against the
 * LIVE devserver (HYLLA.md §9). The phone app renders this same screen, so
 * every viewport project runs it.
 *
 * SEED CONTRACT — the devserver's `--seed-board fixtures/e2e-seed-board.json`
 * writes one card per viewport project, keyed `e2e-board-<project>`, each with
 * a question and a follow-up to it. A question takes one answer, so each
 * project answers ITS OWN card and no two projects race for one question.
 */

const KANBAN_URL = "/kanban.html";
const FIRST = "Which name should the next release use?";
const FOLLOW = "Should the name also appear in the window title?";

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

/** This project's seeded card, read from the devserver — the oracle the DOM is held to. */
async function seededCard(page: Page, project: string): Promise<FreeCard> {
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  const board = (await res.json()) as { free_cards: FreeCard[] };
  const card = board.free_cards.find((c) =>
    c.id.endsWith(`/e2e-board-${project}`),
  );
  if (card === undefined)
    throw new Error(
      `no board card seeded for ${project}; the devserver runs without --seed-board`,
    );
  return card;
}

test.describe("board card (live devserver)", () => {
  test("shows in its column, reads question-first, and takes an answer", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const card = await seededCard(page, project);
    const [first, follow] = card.questions;
    expect(follow.caused_by, "the seed links the follow-up").toBe(first.id);
    expect(first.answers, "a fresh seed holds no answer").toEqual([]);

    await page.goto(KANBAN_URL);
    const button = page.locator(
      `[data-column="${card.column}"] [data-board-card-id="${card.id}"]`,
    );
    await expect(button).toBeVisible({ timeout: 30_000 });
    // Never opened in this browser, so it is new.
    await expect(button).toHaveAccessibleName(
      `Open ${card.title}, 2 open questions, new`,
    );
    // Named up top too: on a phone its column can sit off-screen. The list
    // shows its first three, and the rest on request (DL-517 item 2).
    const waiting = page.locator(`[data-waiting-card-id="${card.id}"]`);
    if ((await waiting.count()) === 0) {
      await expect(page.locator("[data-waiting-card-id]")).toHaveCount(3);
      await page.getByTestId("kanban-waiting-more").click();
    }
    await expect(waiting).toHaveAccessibleName(`${card.title}, 2 open, new`);
    // The title as written, nothing in front of it.
    await expect(waiting.locator("[data-waiting-title]")).toHaveText(
      card.title,
      { useInnerText: true },
    );
    await expect(waiting).toBeInViewport();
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
    // The column's declared words, never its id.
    expect(card.column).toBe("waiting_on_human");
    await expect(detail).toContainText("In Waiting on you");
    await expect(detail).not.toContainText("Run ");

    const q1 = detail.getByRole("listitem", { name: FIRST });
    const q2 = detail.getByRole("listitem", { name: FOLLOW });
    // One box, pinned under the thread, replying to the first open question:
    // that question is why the developer is here.
    const dock = detail.locator("[data-card-dock]");
    const box = dock.getByRole("textbox", { name: `Your reply to: ${FIRST}` });
    await expect(box).toBeFocused();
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

    const after = await seededCard(page, project);
    expect(after.questions[0].answers).toEqual([
      expect.objectContaining({ author: "developer", body: "Fjord" }),
    ]);
    expect(after.questions[1].answers).toEqual([]);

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
    const card = await seededCard(page, testInfo.project.name);
    await page.goto(KANBAN_URL);
    const button = page.locator(`[data-board-card-id="${card.id}"]`);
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
    // The box opens on the first open question, which the other case may
    // already have closed: a comment first, then the follow-up's Reply.
    await detail.getByRole("button", { name: "Comment instead" }).click();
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
