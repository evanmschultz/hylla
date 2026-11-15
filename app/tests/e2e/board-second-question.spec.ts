import type { Locator } from "@playwright/test";
import { ORCH, ownCard } from "./board-own-card";
import { boardTile } from "./board-tile";
import { openPinnedBox } from "./card-box";
import { expect, test } from "./strict-page";
import { workResults, workWrite } from "./work-writes";

/**
 * A card in Waiting on you raises its own question from its title and body.
 * An agent then asks a second question with the very same title. Both show,
 * each answerable; the pinned box takes neither until a Reply is pressed, and
 * the mark on the question says which it answers, against the LIVE devserver.
 */

const KANBAN_URL = "/kanban.html";

interface ReadQuestion {
  node_id: string;
  answers: unknown[];
  raised_by_card?: boolean;
}

/** The pinned box's visible label, as one string. */
async function labelOf(detail: Locator): Promise<string> {
  const label = detail
    .getByTestId("kanban-answer-form")
    .locator("[data-composer-head] label");
  await expect(label).toBeVisible();
  return ((await label.textContent()) ?? "").trim();
}

test("a second question with the card's title is shown, and the box names which it answers", async ({
  page,
}, info) => {
  const card = ownCard(info, "second-question", {
    column: "waiting_on_human",
    title: "Pick the release name",
    body: "The question is asked below.",
  });
  const title = (
    workWrite("hylla_card_get", { card_id: card.key }) as { title: string }
  ).title;
  const [asked] = workResults([
    [
      "hylla_question_ask",
      {
        card_id: card.key,
        author: ORCH,
        title,
        body: "Two names are left.\n\n- Fjord\n- Lagom\n\nReply with the one you want.",
      },
    ],
  ]);
  if (asked.isError)
    throw new Error(`hylla_question_ask refused: ${JSON.stringify(asked)}`);

  const read = workWrite("hylla_card_get", { card_id: card.key }) as {
    questions: ReadQuestion[];
  };
  const open = read.questions.filter((q) => q.answers.length === 0);
  expect(open).toHaveLength(2);
  // The board says which question the card raised. A read without the marker
  // fails here, so this spec never passes on the page's reading of an id.
  expect(
    open.map((q) => typeof q.raised_by_card),
    "every question in the read carries raised_by_card",
  ).toEqual(["boolean", "boolean"]);
  const own = open.filter((q) => q.raised_by_card === true);
  const other = open.filter((q) => q.raised_by_card === false);
  expect(own).toHaveLength(1);
  expect(other).toHaveLength(1);
  const ownId = own[0].node_id;
  const askedId = other[0].node_id;

  await page.goto(KANBAN_URL);
  const opener = await boardTile(page, card.id);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toHaveAttribute("data-card-id", card.id);

  const questions = detail.getByTestId("kanban-questions");
  const askedItem = questions.locator(`[data-question-id="${askedId}"]`);
  await expect(askedItem.getByRole("heading", { name: title })).toBeVisible();
  await expect(
    askedItem.getByRole("button", { name: /full question/i }),
  ).toHaveCount(1);

  await openPinnedBox(detail);
  // With both open the box takes neither, and says to press Reply.
  await expect(detail.locator("[data-pick-question-hint]")).toBeVisible();
  await expect(detail.getByTestId("kanban-answer-form")).toHaveCount(0);
  const ownItem = questions.locator(`[data-question-id="${ownId}"]`);
  await ownItem.getByRole("button", { name: "Reply", exact: true }).click();
  await expect(detail.locator("[data-pick-question-hint]")).toHaveCount(0);
  const before = await labelOf(detail);
  expect(before.startsWith(`Your reply to: ${title}`)).toBe(true);
  // The label keeps to the form's width, its controls in sight.
  const form = detail.getByTestId("kanban-answer-form");
  const formBox = await form.boundingBox();
  const labelBox = await form
    .locator("[data-composer-head] label")
    .boundingBox();
  expect(formBox).not.toBeNull();
  expect(labelBox).not.toBeNull();
  if (formBox !== null && labelBox !== null)
    expect(labelBox.x + labelBox.width).toBeLessThanOrEqual(
      formBox.x + formBox.width + 1,
    );
  await expect(form.getByTestId("composer-fold")).toBeInViewport();

  await askedItem.getByRole("button", { name: "Reply", exact: true }).click();
  await expect(askedItem.getByTestId("kanban-replying-here")).toBeVisible();
  await expect(ownItem.getByTestId("kanban-replying-here")).toHaveCount(0);
  // Both were asked by one author in one minute, so the label may read the
  // same for both: the mark on the question is what says which it answers.
  const onAsked = await labelOf(detail);
  expect(onAsked.startsWith(`Your reply to: ${title}`)).toBe(true);
  expect(onAsked).toContain(`asked by ${ORCH}`);

  workWrite("hylla_question_answer", {
    question_id: ownId,
    author: ORCH,
    body: "Seen.",
  });
  await expect(ownItem).toHaveAttribute("data-question-open", "false", {
    timeout: 30_000,
  });
  await expect(detail.getByText("Seen.", { exact: true })).toBeAttached();
  await expect(askedItem).toContainText("Your reply goes in the box below.");
  // The one open question left needs only its title.
  await expect.poll(() => labelOf(detail)).toBe(`Your reply to: ${title}`);
});
