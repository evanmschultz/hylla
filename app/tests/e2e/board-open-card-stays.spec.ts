import { openCardHeader, openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import { expect, type Locator, type Page, test } from "./protocol-capture";
import { workWrite, workWrites } from "./work-writes";

/**
 * AN OPEN CARD NEVER DISAPPEARS, AND WHAT WAS TYPED INTO IT IS NEVER LOST,
 * whatever someone else does to the board meanwhile. Against the LIVE
 * devserver (HYLLA.md §9), with every outside change made the way an
 * orchestrator makes it: through `hylla serve` on the same work graph.
 *
 * Each case mints its OWN card, keyed by project and case, so no other spec
 * reads it and a retry starts from a card nobody has touched.
 */

const KANBAN_URL = "/kanban.html";
const ORCH = "e2e-orchestrator";
const TYPED = "Pad the strip: four pixels on every side.";
const HEADLINE = "Which padding?";

interface Minted {
  key: string;
  nodeId: string;
  questionId: string;
}

/** A card with one open question, made by the orchestrator. */
function mint(project: string, what: string): Minted {
  // A retry mints a new card: the first try's may be archived or gone.
  const key = `e2e-stays-${what}-${project}-${Date.now().toString(36)}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title: `Stays open: ${what}`,
    body: "Minted by board-open-card-stays.spec.ts.",
  }) as { node_id: string };
  const question = workWrite("hylla_question_ask", {
    card_id: key,
    author: ORCH,
    title: HEADLINE,
    body: "Say how the strip should be padded.",
  }) as { node_id: string };
  return { key, nodeId: card.node_id, questionId: question.node_id };
}

/** Opens the card and types a reply without sending it. */
async function openAndType(
  page: Page,
  card: Minted,
): Promise<{ detail: Locator; box: Locator }> {
  await page.goto(KANBAN_URL);
  const opener = page.locator(`[data-board-card-id="${card.nodeId}"]`);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toBeVisible();
  const box = detail.getByRole("textbox", {
    name: `Your reply to: ${HEADLINE}`,
  });
  // The box starts folded (DL-605 item 3); the person opens it and writes.
  await openPinnedBox(detail);
  await box.click();
  await expect(box).toBeFocused();
  await box.fill(TYPED);
  return { detail, box };
}

/** The card as the orchestrator's own card read returns it. One card, not the
 * whole board: other tests delete their cards while this one reads. */
function readCard(key: string): {
  version: string;
  questions: { node_id: string; answers: { node_id: string }[] }[];
  comments: { node_id: string }[];
  outcomes: { node_id: string }[];
} {
  return workWrite("hylla_card_get", { card_id: key }) as ReturnType<
    typeof readCard
  >;
}

test.describe("an open card stays open (live devserver)", () => {
  test("a comment someone else adds appears in place", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const card = mint(testInfo.project.name, "comment");
    const { detail, box } = await openAndType(page, card);

    workWrites(
      [
        [
          "hylla_card_comment",
          {
            card_id: card.key,
            agent_id: "builder",
            body: "A note from the builder.",
          },
        ],
      ],
      { cardKey: card.key, agentId: "builder" },
    );

    await expect(detail.getByText("A note from the builder.")).toBeVisible({
      timeout: 15_000,
    });
    await expect(detail).toBeVisible();
    await expect(box).toHaveValue(TYPED);
    await expect(box).toBeFocused();
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a second question someone else asks appears in place", async ({
    page,
  }, testInfo) => {
    const card = mint(testInfo.project.name, "question");
    const { detail, box } = await openAndType(page, card);

    workWrite("hylla_question_ask", {
      card_id: card.key,
      author: ORCH,
      title: "And the floating buttons?",
      body: "Say how far from the edge they sit.",
    });

    await expect(
      detail.getByRole("heading", { name: "And the floating buttons?" }),
    ).toBeVisible({ timeout: 15_000 });
    await expect(box).toHaveValue(TYPED);
    await expect(box).toBeFocused();
    // The pinned box stays on the question being typed for; the new one
    // offers its own Reply.
    await expect(detail.getByRole("textbox")).toHaveCount(1);
    await expect(
      detail
        .getByRole("listitem", { name: "And the floating buttons?" })
        .getByRole("button", { name: "Reply" }),
    ).toBeVisible();
  });

  test("a move to another column shows the new column", async ({
    page,
  }, testInfo) => {
    const card = mint(testInfo.project.name, "move");
    const { detail, box } = await openAndType(page, card);
    // Where the card is, in the header the person opens; the box keeps focus.
    await openCardHeader(detail);
    await expect(box).toBeFocused();
    await expect(detail).toContainText("In Backlog");

    workWrite("hylla_card_move", {
      card_key: card.key,
      author: ORCH,
      column: "ready",
    });

    await expect(detail).toContainText("In Ready", { timeout: 15_000 });
    await expect(detail).toBeVisible();
    await expect(box).toHaveValue(TYPED);
    await expect(box).toBeFocused();
  });

  test("a question answered by someone else says so and keeps the typed text", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const card = mint(testInfo.project.name, "answered");
    const { detail, box } = await openAndType(page, card);

    workWrite("hylla_question_answer", {
      question_id: card.questionId,
      author: ORCH,
      body: "Withdrawn: decided elsewhere.",
    });

    const closed = detail.getByTestId("kanban-answer-closed");
    await expect(closed).toBeVisible({ timeout: 15_000 });
    await expect(closed).toContainText("This question was closed.");
    await expect(closed).toContainText("Your text is kept here to copy.");
    await expect(closed).not.toContainText(/not sent|did not send|unsent/i);
    // The same box, still holding the text, still selectable.
    await expect(box).toHaveValue(TYPED);
    await expect(box).toBeFocused();
    await box.selectText();
    expect(
      await box.evaluate((el: HTMLTextAreaElement) =>
        el.value.slice(el.selectionStart, el.selectionEnd),
      ),
    ).toBe(TYPED);
    // What closed it is shown, and nothing offers to send into it.
    await expect(
      detail.getByText("Withdrawn: decided elsewhere."),
    ).toBeVisible();
    await expect(
      detail.getByRole("button", { name: "Send reply" }),
    ).toHaveCount(0);
    await expect(
      detail.getByRole("button", { name: "Copy my text" }),
    ).toBeVisible();
    await page.screenshot({
      path: testInfo.outputPath(
        `card-question-closed-elsewhere-${testInfo.project.name}.png`,
      ),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  for (const how of ["archived", "deleted"] as const) {
    test(`a card ${how} by someone else stays open, says so, and keeps the typed text`, async ({
      page,
    }, testInfo) => {
      const card = mint(testInfo.project.name, how);
      const { detail } = await openAndType(page, card);

      if (how === "archived") {
        workWrite("hylla_card_archive", { card_key: card.key, author: ORCH });
      } else {
        const read = readCard(card.key);
        workWrites([
          [
            "hylla_card_delete",
            {
              card_key: card.key,
              version: read.version,
              thread: [
                ...read.comments.map((c) => c.node_id),
                ...read.outcomes.map((o) => o.node_id),
                ...read.questions.flatMap((q) => [
                  q.node_id,
                  ...q.answers.map((a) => a.node_id),
                ]),
              ],
            },
          ],
        ]);
      }
      // Off the board for everyone else.
      await expect(
        page.locator(`[data-board-card-id="${card.nodeId}"]`),
      ).toHaveCount(0, { timeout: 15_000 });

      const gone = page.getByRole("alertdialog", {
        name: "This card is no longer on the board",
      });
      await expect(gone).toBeVisible();
      await expect(gone).toContainText("archived or deleted");
      await expect(gone).toContainText("What you typed is kept here to copy.");
      await expect(gone).not.toContainText(/not sent|did not send|unsent/i);
      const kept = gone.getByRole("textbox", {
        name: `Your text for: ${HEADLINE}`,
      });
      await expect(kept).toHaveValue(TYPED);
      await expect(
        gone.getByRole("button", { name: "Copy my text" }),
      ).toBeVisible();
      // The card is still there behind the question about it.
      await expect(detail).toBeAttached();
      await page.screenshot({
        path: testInfo.outputPath(
          `card-${how}-elsewhere-${testInfo.project.name}.png`,
        ),
      });

      // Keeping it open leaves the card and the text where they were.
      await gone.getByRole("button", { name: "Keep it open" }).click();
      await expect(gone).toBeHidden();
      await expect(detail).toBeVisible();
      const notice = detail.getByTestId("kanban-card-gone");
      await expect(notice).toContainText("no longer on the board");
      const box = detail.getByRole("textbox", {
        name: `Your reply to: ${HEADLINE}`,
      });
      await expect(box).toHaveValue(TYPED);

      // What the notice says a reply does is what the desktop then does
      // with one: an archived card's question takes it, a deleted card's
      // does not.
      await expect(notice).toContainText("You can still send a reply.");
      await expect(notice).toContainText("An archived card saves it.");
      await expect(notice).toContainText(
        "A deleted card refuses it, and your text stays here.",
      );
      await expect(notice).not.toContainText("is refused");
      await detail.getByRole("button", { name: "Send reply" }).click();
      const item = detail.getByRole("listitem", { name: HEADLINE });
      if (how === "archived") {
        await expect(detail.getByTestId("kanban-answer-status")).toHaveText(
          "Reply saved.",
        );
        // Saved, by the orchestrator's own read of the archived card.
        expect(
          readCard(card.key).questions.map((q) => q.answers.length),
        ).toEqual([1]);
        // And the card kept open says so: no question left reading Open.
        await expect(item).toHaveAttribute("data-question-open", "false");
        await expect(item).toContainText("Closed");
        await expect(item.getByRole("list", { name: "Replies" })).toContainText(
          TYPED,
        );
        await expect(box).toHaveCount(0);
        await expect(notice).not.toContainText("You can still send");
        await expect(page.locator('[role="alert"]')).toHaveCount(0);
      } else {
        const refused = detail.locator('[role="alert"][data-tone="error"]');
        await expect(refused).toContainText("Reply refused");
        await expect(refused).toContainText(`no card "${card.nodeId}"`);
        await expect(box).toHaveValue(TYPED);
        await expect(item).toHaveAttribute("data-question-open", "true");
        await expect(detail.getByTestId("kanban-answer-status")).toHaveText("");
      }
      await page.screenshot({
        path: testInfo.outputPath(
          `card-${how}-answer-sent-${testInfo.project.name}.png`,
        ),
      });
    });
  }
});
