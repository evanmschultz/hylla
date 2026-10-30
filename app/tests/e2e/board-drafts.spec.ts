import { BACKEND_URL } from "./backend";
import { clearCardDrafts } from "./board-drafts";
import { ORCH, ownCard } from "./board-own-card";
import {
  type APIRequestContext,
  expect,
  type TestInfo,
  test,
} from "./protocol-capture";
import { workWrite } from "./work-writes";

/**
 * The helper the shared-card specs start with (`board-drafts.ts`), against the
 * LIVE devserver: it removes the person's comment and answer drafts through
 * the app's own routes, and it says so when the server keeps one.
 */

const ASKED = "Which margin?";

interface Saved {
  outcome: string;
  draft?: { version: string };
}

/** A card of this test's own with one question: its node id and the question's. */
function cardWithQuestion(info: TestInfo): { card: string; question: string } {
  const made = ownCard(info, "drafts", {
    column: "backlog",
    title: "Drafts cleared",
    body: "Made by board-drafts.spec.ts.",
  });
  const asked = workWrite("hylla_question_ask", {
    card_id: made.key,
    author: ORCH,
    title: ASKED,
    body: "Say how wide the margin is.",
  }) as { node_id: string };
  return { card: made.id, question: asked.node_id };
}

async function save(
  request: APIRequestContext,
  target: { card_id: string; question_id?: string },
  text: string,
  base?: string,
): Promise<string> {
  const res = await request.post(`${BACKEND_URL}/draft_save`, {
    data: { ...target, text, to: [], ...(base === undefined ? {} : { base }) },
  });
  expect(res.ok(), `POST /draft_save → ${res.status()}`).toBe(true);
  const saved = (await res.json()) as Saved;
  expect(saved.outcome, JSON.stringify(saved)).toBe("saved");
  return saved.draft?.version ?? "";
}

async function draftOf(
  request: APIRequestContext,
  target: { card_id: string; question_id?: string },
): Promise<unknown> {
  const res = await request.post(`${BACKEND_URL}/draft_get`, { data: target });
  expect(res.ok(), `POST /draft_get → ${res.status()}`).toBe(true);
  return res.json();
}

test.describe("clearing the person's drafts on a shared card (live devserver)", () => {
  test("the comment draft and each answer draft are gone afterwards", async ({
    page,
  }, testInfo) => {
    const { card, question } = cardWithQuestion(testInfo);
    const comment = { card_id: card };
    const answer = { card_id: card, question_id: question };
    await save(page.request, comment, "A comment left unsent.");
    await save(page.request, answer, "An answer left unsent.");

    await clearCardDrafts(page.request, card);

    expect(await draftOf(page.request, comment)).toBeNull();
    expect(await draftOf(page.request, answer)).toBeNull();
  });

  test("a clear the server answers stale fails, naming the draft", async ({
    page,
  }, testInfo) => {
    const { card, question } = cardWithQuestion(testInfo);
    const answer = { card_id: card, question_id: question };
    const first = await save(page.request, answer, "Typed on the Mac.");
    // Another device saves newer words between the helper's read and its
    // clear, so the server keeps them and answers stale: a real refusal.
    let raced = false;
    const request = {
      get: (url: string, options?: Parameters<APIRequestContext["get"]>[1]) =>
        page.request.get(url, options),
      post: async (
        url: string,
        options?: Parameters<APIRequestContext["post"]>[1],
      ) => {
        if (url.endsWith("/draft_clear") && !raced) {
          raced = true;
          await save(page.request, answer, "Typed on the phone since.", first);
        }
        return page.request.post(url, options);
      },
    } as unknown as APIRequestContext;

    await expect(clearCardDrafts(request, card)).rejects.toThrow(
      `POST /draft_clear did not clear the answer draft to question ${question} on card ${card}, text starting "Typed on the Mac."`,
    );
    expect(raced, "the newer save came between the read and the clear").toBe(
      true,
    );
    // The newer words are the server's to keep; the test's own card ends clean.
    await clearCardDrafts(page.request, card);
  });

  test("a card that is not on the board fails before any draft is read", async ({
    page,
  }) => {
    const missing = "hylla.work@main/card/e2e-drafts-no-such-card";
    await expect(clearCardDrafts(page.request, missing)).rejects.toThrow(
      `card ${missing} is not on the board`,
    );
  });
});
