import { BACKEND_URL } from "./backend";
import { boardTile } from "./board-tile";
import { openCardHeader, openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import { expect, type Locator, type Page, test } from "./protocol-capture";
import { workWrite, workWrites } from "./work-writes";

/**
 * AN OPEN CARD NEVER DISAPPEARS, AND WHAT WAS TYPED INTO IT IS NEVER LOST,
 * whatever someone else does to the board meanwhile. Against the LIVE
 * devserver, with every outside change made the way an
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
  const opener = await boardTile(page, card.nodeId);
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

/**
 * The text kept for `box` in this context's recovery store on the devserver,
 * or null when it keeps no such record.
 */
async function keptText(session: string, box: string): Promise<unknown> {
  const response = await fetch(
    `${BACKEND_URL}/recovery?session=${encodeURIComponent(session)}`,
  );
  expect(response.status).toBe(200);
  const loaded = (await response.json()) as {
    records: { key: string; body: Record<string, unknown> }[];
  };
  return loaded.records.find((r) => r.key === box)?.body.text ?? null;
}

function deleteCard(card: Minted): void {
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

  test("a card opened again unchanged reads no thread, and one changed while closed shows the new comment", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const card = mint(testInfo.project.name, "reopen");
    // Every read of this card's whole thread the page sends.
    const reads: string[] = [];
    page.on("request", (request) => {
      const url = new URL(request.url());
      if (
        request.method() !== "OPTIONS" &&
        url.pathname === "/kanban_card" &&
        url.searchParams.get("id") === card.nodeId
      )
        reads.push(request.url());
    });
    await page.goto(KANBAN_URL);
    const opener = await boardTile(page, card.nodeId);
    const detail = page.getByTestId("kanban-card-detail");
    const question = detail.getByRole("listitem", { name: HEADLINE });
    const open = async () => {
      await expect(opener).toBeVisible({ timeout: 30_000 });
      await opener.click();
      await expect(detail).toHaveAttribute("data-card-id", card.nodeId);
      await expect(detail).toHaveAttribute("data-thread-loaded", "true", {
        timeout: 15_000,
      });
    };
    const back = async () => {
      await detail.getByTestId("kanban-card-back").click();
      await expect(detail).toHaveCount(0);
    };
    /** Resolves once a poll begun after this call has read the board's mark. */
    const nextPoll = () =>
      page.waitForRequest(
        (r) => new URL(r.url()).pathname === "/kanban_board_mark",
        { timeout: 15_000 },
      );

    await open();
    await expect(question).toBeVisible();
    expect(reads).toHaveLength(1);
    await back();
    await nextPoll();

    // Unchanged while closed: the kept thread shows, and nothing is read.
    await open();
    await expect(question).toBeVisible();
    await nextPoll();
    await nextPoll();
    expect(reads, reads.join("\n")).toHaveLength(1);
    await back();

    workWrites(
      [
        [
          "hylla_card_comment",
          {
            card_id: card.key,
            agent_id: "builder",
            body: "Written while the card was closed.",
          },
        ],
      ],
      { cardKey: card.key, agentId: "builder" },
    );
    // Opened before or after the board's poll sees the comment, the card
    // reads its thread again and shows it.
    await open();
    await expect(
      detail.getByText("Written while the card was closed."),
    ).toBeVisible({ timeout: 15_000 });
    expect(reads.length).toBeGreaterThanOrEqual(2);
    await expect(detail.getByTestId("kanban-thread-stale")).toHaveCount(0);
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

  test("a reply already in flight when its card is deleted is refused and keeps the text", async ({
    page,
  }, testInfo) => {
    const card = mint(testInfo.project.name, "deleted-in-flight");
    const { detail, box } = await openAndType(page, card);
    const send = detail.getByRole("button", { name: "Send reply" });
    await expect(send).toBeEnabled();
    let attempted = 0;
    await page.route("**/card_answer", async (route) => {
      attempted += 1;
      // The browser has sent, but the real server has not received the reply.
      deleteCard(card);
      await route.continue();
    });
    await send.click();
    const gone = page.getByRole("alertdialog", {
      name: "This card is no longer on the board",
    });
    await expect(gone).toBeVisible();
    await gone.getByRole("button", { name: "Keep it open" }).click();
    const refused = detail.locator('[role="alert"][data-tone="error"]');
    await expect(refused).toContainText("Reply refused");
    await expect(refused).toContainText(`no card "${card.nodeId}"`);
    await expect(box).toHaveValue(TYPED);
    const item = detail.getByRole("listitem", { name: HEADLINE });
    await expect(item).toHaveAttribute("data-question-open", "true");
    await expect(item.getByRole("list", { name: "Replies" })).toHaveCount(0);
    await expect(detail.getByTestId("kanban-answer-status")).toHaveText("");
    expect(attempted).toBe(1);
    await page.screenshot({
      path: testInfo.outputPath(
        `card-deleted-in-flight-refused-${testInfo.project.name}.png`,
      ),
    });
  });

  for (const how of ["archived", "deleted"] as const) {
    test(`a card ${how} by someone else stays open, says so, and keeps the typed text`, async ({
      page,
      recoverySession,
    }, testInfo) => {
      const card = mint(testInfo.project.name, how);
      const saved = page.waitForResponse(async (response) => {
        if (
          !response.url().endsWith("/draft_save") ||
          response.request().postDataJSON()?.question_id !== card.questionId ||
          response.request().postDataJSON()?.text !== TYPED
        )
          return false;
        return (await response.json()).outcome === "saved";
      });
      const { detail } = await openAndType(page, card);
      // A saved draft removed by deletion must be reconciled on the next read.
      await saved;

      if (how === "archived") {
        workWrite("hylla_card_archive", { card_key: card.key, author: ORCH });
      } else {
        deleteCard(card);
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

      // The card is read again off the board: one that is gone says deleted,
      // and one that is still read says both, since it may be either.
      if (how === "archived") {
        await expect(notice).toContainText(
          "An archived card can still save a reply.",
        );
        await expect(notice).toContainText(
          "A deleted card cannot. Your text stays here.",
        );
      } else {
        await expect(notice).toContainText("Someone deleted it.");
        await expect(notice).toContainText(
          "It cannot save a reply. Your text stays here.",
        );
      }
      await expect(notice).not.toContainText("You can still send");
      const send = detail.getByRole("button", { name: "Send reply" });
      const item = detail.getByRole("listitem", { name: HEADLINE });
      if (how === "archived") {
        await expect(send).toBeEnabled();
        await send.click();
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
        await expect(detail.getByTestId("draft-card-gone")).toBeVisible();
        await expect(send).toHaveAttribute("aria-disabled", "true");
        // The held reason leads; the shortcut hint shares the description.
        await expect(send).toHaveAccessibleDescription(
          /^This card was deleted, so nothing can be sent to it\./,
        );
        const attempted: string[] = [];
        page.on("request", (request) => {
          if (request.url().endsWith("/card_answer"))
            attempted.push(request.url());
        });
        // A real keyboard shortcut must respect the same hold as the button.
        await box.press("Control+Enter");
        await box.press("Meta+Enter");
        // The held button stays focusable; keyboard activation must not send.
        await send.focus();
        for (const key of ["Enter", "Space"]) {
          await expect(send).toBeFocused();
          await page.keyboard.press(key);
          await expect(detail).toBeVisible();
          await expect(notice).toBeVisible();
          await expect(detail.getByTestId("draft-card-gone")).toBeVisible();
          await expect(box).toHaveValue(TYPED);
          expect(attempted).toEqual([]);
        }
        await expect(box).toHaveValue(TYPED);
        await expect(item).toHaveAttribute("data-question-open", "true");
        await expect(item.getByRole("list", { name: "Replies" })).toHaveCount(
          0,
        );
        await expect(detail.getByTestId("kanban-answer-status")).toHaveText("");
        await expect(
          detail.locator('[role="alert"][data-tone="error"]'),
        ).toHaveCount(0);
        expect(attempted).toEqual([]);
      }
      await page.screenshot({
        path: testInfo.outputPath(
          `card-${how}-answer-${how === "archived" ? "sent" : "held"}-${testInfo.project.name}.png`,
        ),
      });
      if (how === "deleted") {
        // The reply box's record in the recovery store (`fieldPlace`).
        const box = `answer/${encodeURIComponent(card.nodeId)}/${encodeURIComponent(card.questionId)}`;
        const loaded = page.waitForResponse(
          (response) => new URL(response.url()).pathname === "/recovery",
        );
        await page.reload();
        await loaded;
        await expect(page.locator("[data-board-card-id]").first()).toBeVisible({
          timeout: 30_000,
        });
        // A deleted card cannot be reopened from the board. Its local words
        // must survive reload even though the board no longer holds a draft.
        expect(await keptText(recoverySession, box)).toBe(TYPED);
      }
    });
  }
});
