// @vitest-environment jsdom

import { readFieldDraft } from "@/lib/fieldDraft";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { HyllaClient, KanbanFreeCard } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DraftBoard, emptyBoard } from "./boardDraft.test-support";
import { desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { answerDraftKey } from "./keptText";
import { openPinnedBox } from "./pinnedBox.test-support";
import { useKanbanBoard } from "./useKanbanBoard";

// The card and Hylla's own client run for real; the desktop answers through
// Tauri's IPC mock, its draft store kept by `DraftBoard`.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * The person's comment and answer drafts on a card are the board's as well
 * as this device's: what another device left opens here, what is
 * typed here reaches the board with no one picked, and a send takes the
 * board's copy away. The desktop and the phone run the same boxes.
 */

const submitGuard = vi.hoisted(() => ({ bypassComposerHold: false }));

vi.mock("./Composer", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./Composer")>();
  return {
    ...actual,
    Composer: (props: Parameters<typeof actual.Composer>[0]) => (
      <actual.Composer
        {...props}
        heldWhy={submitGuard.bypassComposerHold ? undefined : props.heldWhy}
      />
    ),
  };
});

beforeEach(() => stubDraftStorage());
afterEach(() => {
  submitGuard.bypassComposerHold = false;
  cleanup();
  clearMocks();
  vi.unstubAllEnvs();
});

const CARD = "hylla.work@main/card/drafts";
const QUESTION = "hylla.work@main/question/ship";
const ME = "developer";

function card(over: Partial<KanbanFreeCard> = {}): KanbanFreeCard {
  return {
    id: CARD,
    title: "Ship the drafts",
    column: "todo",
    branch: null,
    body: "",
    version: "v1",
    author: ME,
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
    writers: [ME],
    to: [],
    ...over,
  };
}

/** The board's own reader, polling as the board page's does. */
function Watch({ client }: { client: HyllaClient }): null {
  useKanbanBoard(client, 150);
  return null;
}

function panel(shown: KanbanFreeCard, board = new DraftBoard()) {
  const d = desktop({
    ...board.answers(),
    hylla_kanban_board: () => emptyBoard(),
    hylla_card_comment: () => ({
      node_id: "hylla.work@main/comment/new",
      card_id: CARD,
      attached: 0,
    }),
    hylla_card_answer: () => ({
      answer_id: "hylla.work@main/answer/new",
      run_id: null,
      step_key: null,
      run_status: null,
    }),
  });
  render(
    <>
      <Watch client={d.client} />
      <KanbanCardDetail
        card={shown}
        person={ME}
        recipientsDefault={[]}
        participants={["planner", ME]}
        client={d.client}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />
    </>,
  );
  openPinnedBox();
  return { d, board };
}

const box = (form: string) =>
  within(screen.getByTestId(form)).getByRole("textbox") as HTMLTextAreaElement;

for (const build of ["desktop", "phone"] as const) {
  describe(`a comment draft on the board (${build})`, () => {
    beforeEach(() => {
      if (build === "phone") vi.stubEnv("MODE", "mobile");
    });

    it("opens what another device left in the comment box", async () => {
      const board = new DraftBoard();
      board.put({ card_id: CARD }, "Started on the other device");
      panel(card(), board);
      await waitFor(() =>
        expect(box("kanban-comment-form").value).toBe(
          "Started on the other device",
        ),
      );
    });

    it("saves what is typed to the board, though no one is picked", async () => {
      const { board } = panel(card());
      await waitFor(() =>
        expect(
          within(screen.getByTestId("kanban-comment-form")).queryAllByRole(
            "button",
            { name: /^Remove / },
          ),
        ).toEqual([]),
      );
      fireEvent.change(box("kanban-comment-form"), {
        target: { value: "For no one yet" },
      });
      await waitFor(() =>
        expect(board.read({ card_id: CARD })?.text).toBe("For no one yet"),
      );
      expect(board.read({ card_id: CARD })?.to).toEqual([]);
    });

    it("shows the other device's text beside this one's, and nothing else, when both wrote", async () => {
      const board = new DraftBoard();
      board.put({ card_id: CARD }, "start");
      panel(card(), board);
      await waitFor(() =>
        expect(box("kanban-comment-form").value).toBe("start"),
      );
      const form = screen.getByTestId("kanban-comment-form");
      expect(within(form).queryAllByRole("alert")).toEqual([]);
      board.put({ card_id: CARD }, "The phone's newer words");
      fireEvent.change(box("kanban-comment-form"), {
        target: { value: "The Mac's words" },
      });
      const clash = await within(form).findByTestId("draft-clash");
      expect(clash.textContent).toContain("The phone's newer words");
      expect(within(form).getAllByRole("alert")).toEqual([clash]);
      expect(box("kanban-comment-form").value).toBe("The Mac's words");
    });

    it("Send is off on a deleted card, and says why, where the gone notice shows", async () => {
      const board = new DraftBoard();
      board.put({ card_id: CARD }, "Begun", ["planner"]);
      const { d } = panel(card(), board);
      await waitFor(() =>
        expect(box("kanban-comment-form").value).toBe("Begun"),
      );
      const form = screen.getByTestId("kanban-comment-form");
      const send = () =>
        within(form).getByRole("button", { name: "Send comment" });
      expect(send().getAttribute("aria-disabled")).toBe(null);
      board.deleteCard();
      fireEvent.change(box("kanban-comment-form"), {
        target: { value: "Begun, on a card now gone" },
      });
      const gone = await within(form).findByTestId(
        "draft-card-gone",
        {},
        { timeout: 3000 },
      );
      // Said over the box, as a refusal is, so the fit keeps it, the words
      // and Send in sight together.
      expect(gone.closest("[data-composer-alerts]")).not.toBe(null);
      expect(send().getAttribute("aria-disabled")).toBe("true");
      const why = send().getAttribute("aria-describedby");
      expect(why).not.toBe(null);
      const descriptions = (why ?? "").split(/\s+/).filter(Boolean);
      expect(descriptions.length).toBeGreaterThan(0);
      expect(descriptions.every((id) => document.getElementById(id))).toBe(
        true,
      );
      // Read with the gone notice over the box, the one place it is said.
      expect(descriptions).toContain(gone.id);
      await act(async () => {
        fireEvent.click(send());
      });
      expect(d.calls("hylla_card_comment")).toEqual([]);
      expect(box("kanban-comment-form").value).toBe(
        "Begun, on a card now gone",
      );
    });

    it("an archived card is said over the box, the words kept, and no unreached board said", async () => {
      const board = new DraftBoard();
      board.put({ card_id: CARD }, "Begun", ["planner"]);
      panel(card(), board);
      await waitFor(() =>
        expect(box("kanban-comment-form").value).toBe("Begun"),
      );
      const form = screen.getByTestId("kanban-comment-form");
      board.archived = true;
      fireEvent.change(box("kanban-comment-form"), {
        target: { value: "Begun, on a card now archived" },
      });
      const archived = await within(form).findByTestId(
        "draft-card-archived",
        {},
        { timeout: 3000 },
      );
      expect(archived.textContent).toBe(
        "This card is archived. Unarchive it to keep writing.",
      );
      expect(archived.closest("[data-composer-alerts]")).not.toBe(null);
      expect(within(form).queryByTestId("draft-unsaved")).toBe(null);
      expect(box("kanban-comment-form").value).toBe(
        "Begun, on a card now archived",
      );
    });

    it("an open box asks before it drops the words another device sent, and keeps what was typed since", async () => {
      const board = new DraftBoard();
      board.put({ card_id: CARD }, "Sent on the other device");
      panel(card(), board);
      await waitFor(() =>
        expect(box("kanban-comment-form").value).toBe(
          "Sent on the other device",
        ),
      );
      board.deleteDraft({ card_id: CARD });
      const form = screen.getByTestId("kanban-comment-form");
      const sent = await within(form).findByTestId(
        "draft-clash",
        {},
        { timeout: 3000 },
      );
      expect(sent.textContent).toContain(
        "This draft was sent or removed on another device.",
      );
      expect(box("kanban-comment-form").value).toBe("Sent on the other device");
      fireEvent.click(
        within(form).getByRole("button", { name: "Clear this box" }),
      );
      // Cleared once the words are set aside on this device.
      await waitFor(() => expect(box("kanban-comment-form").value).toBe(""));
      expect(within(form).queryByTestId("draft-clash")).toBe(null);

      // A new draft typed, then sent elsewhere while more is typed here.
      fireEvent.change(box("kanban-comment-form"), {
        target: { value: "A second thought" },
      });
      await waitFor(() =>
        expect(board.read({ card_id: CARD })?.text).toBe("A second thought"),
      );
      fireEvent.change(box("kanban-comment-form"), {
        target: { value: "A second thought, and more" },
      });
      board.deleteDraft({ card_id: CARD });
      const clash = await within(form).findByTestId(
        "draft-clash",
        {},
        { timeout: 3000 },
      );
      expect(clash.textContent).toContain(
        "This draft was sent or removed on another device.",
      );
      expect(box("kanban-comment-form").value).toBe(
        "A second thought, and more",
      );
    });
  });
}

describe("an answer draft on the board", () => {
  const asked = () =>
    card({
      author: "planner",
      writers: ["planner", ME],
      questions: [
        {
          id: QUESTION,
          author: "planner",
          title: "Ship it?",
          body: "Ship it?",
          caused_by: null,
          answers: [],
          to: [ME],
        },
      ],
    });

  it("opens what another device left in the reply box, and is the question's own", async () => {
    const board = new DraftBoard();
    board.put(
      { card_id: CARD, question_id: QUESTION },
      "Yes, once it is green",
    );
    panel(asked(), board);
    await waitFor(() =>
      expect(box("kanban-answer-form").value).toBe("Yes, once it is green"),
    );
    expect(board.read({ card_id: CARD })).toBeUndefined();
  });

  it("shows the other device's answer beside this one's, and nothing else, when both wrote", async () => {
    const board = new DraftBoard();
    const target = { card_id: CARD, question_id: QUESTION };
    board.put(target, "start");
    panel(asked(), board);
    await waitFor(() => expect(box("kanban-answer-form").value).toBe("start"));
    const form = screen.getByTestId("kanban-answer-form");
    expect(within(form).queryAllByRole("alert")).toEqual([]);
    board.put(target, "No, wait for the phone");
    fireEvent.change(box("kanban-answer-form"), {
      target: { value: "Yes, from the Mac" },
    });
    const clash = await within(form).findByTestId("draft-clash");
    expect(clash.textContent).toContain("No, wait for the phone");
    expect(within(form).getAllByRole("alert")).toEqual([clash]);
    expect(box("kanban-answer-form").value).toBe("Yes, from the Mac");
  });

  it("Send is off on a deleted card's question, and says why", async () => {
    const board = new DraftBoard();
    board.put({ card_id: CARD, question_id: QUESTION }, "Yes", ["planner"]);
    const { d } = panel(asked(), board);
    await waitFor(() => expect(box("kanban-answer-form").value).toBe("Yes"));
    const form = screen.getByTestId("kanban-answer-form");
    expect(form.querySelector("[data-composer-hint]")?.textContent).toBe(
      "Ctrl+Enter or ⌘+Enter sends.",
    );
    board.deleteCard();
    fireEvent.change(box("kanban-answer-form"), {
      target: { value: "Yes, on a card now gone" },
    });
    const gone = await within(form).findByTestId(
      "draft-card-gone",
      {},
      { timeout: 3000 },
    );
    expect(gone.closest("[data-composer-alerts]")).not.toBe(null);
    const send = within(form).getByRole("button", { name: /^Send/ });
    expect(send.getAttribute("aria-disabled")).toBe("true");
    const descriptions = (send.getAttribute("aria-describedby") ?? "")
      .split(/\s+/)
      .filter(Boolean);
    expect(descriptions.length).toBeGreaterThan(0);
    expect(descriptions.every((id) => document.getElementById(id))).toBe(true);
    expect(descriptions).toContain(gone.id);
    await act(async () => {
      fireEvent.click(send);
    });
    expect(d.calls("hylla_card_answer")).toEqual([]);
    expect(form.querySelector("[data-composer-hint]")).toBeNull();
    expect(box("kanban-answer-form").value).toBe("Yes, on a card now gone");
  });

  it.each([
    false,
    true,
  ])("the answer submit handler guards a deleted card without Composer's hold (gone=%s)", async (gone) => {
    // Keep the real form and handler; only the redundant button hold is absent.
    submitGuard.bypassComposerHold = true;
    const board = new DraftBoard();
    board.put({ card_id: CARD, question_id: QUESTION }, "Yes", ["planner"]);
    const { d } = panel(asked(), board);
    const reply = (await screen.findByRole("textbox", {
      name: /Your reply to: Ship it\?/,
    })) as HTMLTextAreaElement;
    await waitFor(() => expect(reply.value).toBe("Yes"));
    const form = reply.closest("form");
    expect(form).not.toBeNull();
    if (form === null) throw new Error("The reply box must belong to a form");
    expect(form.tagName).toBe("FORM");
    if (gone) board.deleteCard();
    const text = "Yes, keep this answer";
    fireEvent.change(reply, {
      target: { value: text },
    });
    await waitFor(() => expect(reply.value).toBe(text));
    if (gone) {
      await within(form).findByTestId("draft-card-gone", {}, { timeout: 3000 });
    } else {
      await waitFor(() =>
        expect(board.read({ card_id: CARD, question_id: QUESTION })?.text).toBe(
          text,
        ),
      );
    }
    expect(
      within(form)
        .getByRole("button", { name: /^Send/ })
        .getAttribute("aria-disabled"),
    ).toBe(null);
    await act(async () => {
      fireEvent.submit(form);
    });
    if (gone) {
      expect(d.calls("hylla_card_answer")).toEqual([]);
      expect(reply.isConnected).toBe(true);
      expect(reply.value).toBe(text);
      expect(readFieldDraft(answerDraftKey(CARD, QUESTION))).toBe(text);
    } else {
      expect(d.calls("hylla_card_answer")).toHaveLength(1);
      await waitFor(() => {
        expect(readFieldDraft(answerDraftKey(CARD, QUESTION))).toBe("");
        expect(
          board.read({ card_id: CARD, question_id: QUESTION }),
        ).toBeUndefined();
        expect(reply.isConnected).toBe(false);
      });
    }
  });

  it("an archived card's question is said over the reply box, the words kept", async () => {
    const board = new DraftBoard();
    const target = { card_id: CARD, question_id: QUESTION };
    board.put(target, "Yes", ["planner"]);
    panel(asked(), board);
    await waitFor(() => expect(box("kanban-answer-form").value).toBe("Yes"));
    const form = screen.getByTestId("kanban-answer-form");
    board.archived = true;
    fireEvent.change(box("kanban-answer-form"), {
      target: { value: "Yes, on a card now archived" },
    });
    const archived = await within(form).findByTestId(
      "draft-card-archived",
      {},
      { timeout: 3000 },
    );
    expect(archived.closest("[data-composer-alerts]")).not.toBe(null);
    expect(form.querySelector("[data-composer-hint]")?.textContent).toBe(
      "Ctrl+Enter or ⌘+Enter sends.",
    );
    expect(box("kanban-answer-form").value).toBe("Yes, on a card now archived");
  });

  it("goes from the board once the reply is sent", async () => {
    const board = new DraftBoard();
    board.put({ card_id: CARD, question_id: QUESTION }, "Yes, ship it", [
      "planner",
    ]);
    panel(asked(), board);
    await waitFor(() =>
      expect(box("kanban-answer-form").value).toBe("Yes, ship it"),
    );
    const form = screen.getByTestId("kanban-answer-form");
    await act(async () => {
      fireEvent.click(within(form).getByRole("button", { name: /^Send/ }));
    });
    await waitFor(() =>
      expect(
        board.read({ card_id: CARD, question_id: QUESTION }),
      ).toBeUndefined(),
    );
  });
});

describe("a deleted card's view", () => {
  const cases = [
    {
      name: "the comment box",
      form: "kanban-comment-form",
      target: { card_id: CARD },
      shown: () => card(),
    },
    {
      name: "the reply box",
      form: "kanban-answer-form",
      target: { card_id: CARD, question_id: QUESTION },
      shown: () =>
        card({
          author: "planner",
          writers: ["planner", ME],
          questions: [
            {
              id: QUESTION,
              author: "planner",
              title: "Ship it?",
              body: "Ship it?",
              caused_by: null,
              answers: [],
              to: [ME],
            },
          ],
        }),
    },
  ];

  it("says the card was deleted once, and Send is described by that one notice", async () => {
    for (const c of cases) {
      const board = new DraftBoard();
      board.put(c.target, "Begun", ["planner"]);
      panel(c.shown(), board);
      await waitFor(() => expect(box(c.form).value).toBe("Begun"));
      const form = screen.getByTestId(c.form);
      board.deleteCard();
      fireEvent.change(box(c.form), { target: { value: "Begun, now gone" } });
      const gone = await within(form).findByTestId(
        "draft-card-gone",
        {},
        { timeout: 3000 },
      );
      const said = [...document.body.querySelectorAll("*")].filter(
        (el) =>
          el.children.length === 0 &&
          (el.textContent ?? "").includes("card was deleted"),
      );
      expect(said, c.name).toEqual([gone]);
      const send = within(form).getByRole("button", { name: /^Send/ });
      expect(send.getAttribute("aria-describedby"), c.name).toBe(gone.id);
      expect(gone.textContent, c.name).toContain("nothing can be sent to it");
      cleanup();
    }
  }, 15_000);
});

describe("a comment sent", () => {
  it("takes the board's copy away", async () => {
    const board = new DraftBoard();
    board.put({ card_id: CARD }, "Sending this", ["planner"]);
    const { d } = panel(card(), board);
    await waitFor(() =>
      expect(box("kanban-comment-form").value).toBe("Sending this"),
    );
    const form = screen.getByTestId("kanban-comment-form");
    await act(async () => {
      fireEvent.click(
        within(form).getByRole("button", { name: "Send comment" }),
      );
    });
    await waitFor(() => expect(board.read({ card_id: CARD })).toBeUndefined());
    expect(d.calls("hylla_card_comment")).toHaveLength(1);
  });
});
