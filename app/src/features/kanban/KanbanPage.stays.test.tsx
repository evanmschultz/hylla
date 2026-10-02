// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  type HyllaClient,
  HyllaClientError,
  type KanbanBoard,
  type KanbanFreeCard,
} from "@/lib/hylla";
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
import { answerDraftKey } from "./KanbanCardDetail";
import KanbanPage from "./KanbanPage";
import { POLL_INTERVAL_MS } from "./useWorkflowEvents";

/**
 * AN OPEN CARD NEVER DISAPPEARS, AND ITS TYPED TEXT IS NEVER LOST, whoever
 * changes the board. Each case opens a card, types an answer without sending
 * it, then lets the next board read bring a change somebody else made.
 */

let kept: Storage;
beforeEach(() => {
  kept = stubDraftStorage();
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

const CARD = "hylla.work@main/card/k1";
const Q = "hylla.work@main/question/k1-q1";
const BOX = "Your answer to: Which name?";
const TYPED = "Fjord, because it is short.";
/** Any wording that says a text was not sent. */
const UNSENT_CLAIM = /not sent|did not send|unsent/i;
/** Whether anything shown or named under `el` says a text was not sent. */
function saysUnsent(el: HTMLElement): boolean {
  return (
    UNSENT_CLAIM.test(el.textContent ?? "") ||
    [...el.querySelectorAll("[aria-label]")].some((named) =>
      UNSENT_CLAIM.test(named.getAttribute("aria-label") ?? ""),
    )
  );
}
/** Longer than one poll, so the next read has landed. */
const NEXT_READ = { timeout: POLL_INTERVAL_MS * 3 };

function freeCard(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Release name",
    column: "backlog",
    branch: null,
    body: "The next build needs a name.",
    version: "v1",
    comments: [],
    questions: [
      {
        id: Q,
        author: "orchestrator",
        title: "Which name?",
        body: "Fjord or Lagom.",
        caused_by: null,
        answers: [],
      },
    ],
    outcomes: [],
  };
}

function boardOf(cards: KanbanFreeCard[]): KanbanBoard {
  return {
    columns: [
      { name: "backlog", position: 0 },
      { name: "ready", position: 1 },
    ],
    runs: [],
    cards: [],
    free_cards: cards,
  };
}

/** The page over a board the test changes; opens the card and types. */
async function openAndType() {
  const world = { cards: [freeCard()] };
  const client = {
    kanbanBoard: vi.fn(async () => boardOf(world.cards)),
    kanbanCardAnswer: vi.fn(),
    kanbanCardDelete: vi.fn(),
    workflowEvents: vi.fn(async () => ({ items: [], truncated: false })),
  } as unknown as HyllaClient;
  render(<KanbanPage client={client} />);
  fireEvent.click(
    await screen.findByRole("button", {
      name: "Open Release name, 1 open question",
    }),
  );
  const panel = await screen.findByRole("dialog", { name: "Release name" });
  const box = (await screen.findByLabelText(BOX)) as HTMLTextAreaElement;
  fireEvent.change(box, { target: { value: TYPED } });
  expect(kept.getItem(`hylla:field-draft:${answerDraftKey(CARD, Q)}`)).toBe(
    TYPED,
  );
  /** Somebody else's change, seen at the next read. */
  const change = (edit: (card: KanbanFreeCard) => KanbanFreeCard | null) => {
    const next = edit(world.cards[0] ?? freeCard());
    world.cards = next === null ? [] : [next];
  };
  return { panel, box, change, world, client };
}

describe("a card open while somebody else changes the board", () => {
  it("shows a new comment in place and keeps the box and its text", async () => {
    const { panel, box, change } = await openAndType();
    change((c) => ({
      ...c,
      comments: [{ id: "c1", author: "builder", body: "A note from outside." }],
    }));
    await waitFor(
      () => expect(panel.textContent).toContain("A note from outside."),
      NEXT_READ,
    );
    expect(screen.getByLabelText(BOX)).toBe(box);
    expect(box.value).toBe(TYPED);
  });

  it("shows a new question in place and keeps the box and its text", async () => {
    const { panel, box, change } = await openAndType();
    change((c) => ({
      ...c,
      questions: [
        ...c.questions,
        {
          id: "hylla.work@main/question/k1-q2",
          author: "orchestrator",
          title: "And the icon?",
          body: "",
          caused_by: null,
          answers: [],
        },
      ],
    }));
    await waitFor(
      () => expect(panel.textContent).toContain("And the icon?"),
      NEXT_READ,
    );
    expect(screen.getByLabelText(BOX)).toBe(box);
    expect(box.value).toBe(TYPED);
    expect(
      (
        screen.getByLabelText(
          "Your answer to: And the icon?",
        ) as HTMLTextAreaElement
      ).value,
    ).toBe("");
  });

  it("shows the new column after a move and keeps the box and its text", async () => {
    const { panel, box, change } = await openAndType();
    expect(panel.textContent).toContain("In Backlog");
    change((c) => ({ ...c, column: "ready", version: "v2" }));
    await waitFor(
      () => expect(panel.textContent).toContain("In Ready"),
      NEXT_READ,
    );
    expect(screen.getByLabelText(BOX)).toBe(box);
    expect(box.value).toBe(TYPED);
  });

  it("says a question was closed by someone else, and keeps the same box with the text", async () => {
    const { panel, box, change } = await openAndType();
    change((c) => ({
      ...c,
      questions: [
        {
          ...c.questions[0],
          answers: [{ id: "a1", author: "orchestrator", body: "Withdrawn." }],
        },
      ],
    }));
    const closed = await screen.findByTestId(
      "kanban-answer-closed",
      undefined,
      NEXT_READ,
    );
    expect(closed.textContent).toBe(
      "Someone else answered or withdrew this question.Your text was not sent. It is kept here to copy.",
    );
    // The same element: focus, the keyboard under it and the text all stay.
    expect(screen.getByLabelText(BOX)).toBe(box);
    expect(box.value).toBe(TYPED);
    expect(box.disabled).toBe(false);
    expect(panel.textContent).toContain("Withdrawn.");
    expect(within(panel).queryByRole("button", { name: "Send answer" })).toBe(
      null,
    );
    expect(
      within(panel).getByRole("button", { name: "Copy my text" }),
    ).toBeTruthy();

    // Thrown away on the reader's word only, and then the box goes.
    fireEvent.click(
      within(panel).getByRole("button", { name: "Discard my text" }),
    );
    expect(kept.length).toBe(0);
    expect(screen.queryByTestId("kanban-answer-closed")).toBe(null);
    expect(screen.queryByLabelText(BOX)).toBe(null);
  });

  it("copies the kept text and says so", async () => {
    const written: string[] = [];
    vi.stubGlobal("navigator", {
      ...navigator,
      clipboard: {
        writeText: async (text: string) => {
          written.push(text);
        },
      },
    });
    const { panel, change } = await openAndType();
    change((c) => ({
      ...c,
      questions: [
        {
          ...c.questions[0],
          answers: [{ id: "a1", author: "orchestrator", body: "Withdrawn." }],
        },
      ],
    }));
    await screen.findByTestId("kanban-answer-closed", undefined, NEXT_READ);
    await act(async () => {
      fireEvent.click(
        within(panel).getByRole("button", { name: "Copy my text" }),
      );
    });
    expect(written).toEqual([TYPED]);
    expect(panel.textContent).toContain("Copied.");
  });

  /**
   * A send that gave up can still land. The question then reads answered with
   * this reader's own words, which is not somebody else closing it.
   */
  it("does not call the reader's own answer, landed late, somebody else's", async () => {
    const { panel, change } = await openAndType();
    change((c) => ({
      ...c,
      questions: [
        {
          ...c.questions[0],
          answers: [{ id: "a1", author: "developer", body: TYPED }],
        },
      ],
    }));
    await waitFor(
      () => expect(panel.textContent).toContain("Answered"),
      NEXT_READ,
    );
    expect(screen.queryByTestId("kanban-answer-closed")).toBe(null);
    expect(screen.queryByLabelText(BOX)).toBe(null);
    await waitFor(() => expect(kept.length).toBe(0));
  });

  it("keeps the card open when it leaves the board, says so, and shows the typed text to copy", async () => {
    const onClosed = vi.fn();
    const { panel, box, change } = await openAndType();
    panel.addEventListener("animationend", onClosed);
    // Archived and deleted read the same from here: the card is off the board.
    change(() => null);

    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(ask.textContent).toContain(
      "Someone archived or deleted it while you had it open.",
    );
    expect(ask.textContent).toContain(
      "What you typed was not sent. It is kept here to copy.",
    );
    const keptBox = within(ask).getByLabelText(
      "Your unsent answer to: Which name?",
    ) as HTMLTextAreaElement;
    expect(keptBox.value).toBe(TYPED);
    expect(keptBox.readOnly).toBe(true);
    // The safe choice holds focus, and shows that it does.
    const keep = within(ask).getByRole("button", { name: "Keep it open" });
    expect(document.activeElement).toBe(keep);
    expect(keep.hasAttribute("data-focus-ring")).toBe(true);
    // The card is still mounted behind the question about it.
    expect(panel.isConnected).toBe(true);

    fireEvent.click(keep);
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBe(null));
    expect(screen.getByRole("dialog", { name: "Release name" })).toBe(panel);
    expect(screen.getByTestId("kanban-card-gone").textContent).toContain(
      "This card is no longer on the board.",
    );
    expect(screen.getByLabelText(BOX)).toBe(box);
    expect(box.value).toBe(TYPED);
    // Told once: later reads of the same board do not ask again.
    await new Promise((r) => setTimeout(r, POLL_INTERVAL_MS * 1.5));
    expect(screen.queryByRole("alertdialog")).toBe(null);
    expect(screen.getByRole("dialog", { name: "Release name" })).toBe(panel);
  }, 15_000);

  it("shows text stranded on a question someone closed, when the card then leaves the board", async () => {
    const { change } = await openAndType();
    change((c) => ({
      ...c,
      questions: [
        {
          ...c.questions[0],
          answers: [{ id: "a1", author: "orchestrator", body: "Withdrawn." }],
        },
      ],
    }));
    await screen.findByTestId("kanban-answer-closed", undefined, NEXT_READ);
    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(ask.textContent).not.toContain("You had typed nothing into it.");
    expect(ask.textContent).toContain(
      "What you typed was not sent. It is kept here to copy.",
    );
    expect(
      (
        within(ask).getByLabelText(
          "Your unsent answer to: Which name?",
        ) as HTMLTextAreaElement
      ).value,
    ).toBe(TYPED);
  }, 15_000);

  /**
   * A board read that lands while a delete is being written holds the card
   * with its thread already gone. The read after it holds no card. In that
   * order, the card kept open is the card as it was, with the typed text.
   */
  it("keeps the typed text when a read holds the card without its thread just before it leaves", async () => {
    const { panel, box, change, client } = await openAndType();
    const read = client.kanbanBoard as ReturnType<typeof vi.fn>;
    /** A read asked for after this call has landed in the page. */
    const nextRead = async () => {
      const asked = read.mock.calls.length;
      await waitFor(
        () => expect(read.mock.calls.length).toBeGreaterThan(asked),
        NEXT_READ,
      );
      await act(async () => {
        await read.mock.results[asked].value;
      });
    };

    change((c) => ({ ...c, questions: [], comments: [], outcomes: [] }));
    await nextRead();
    // The half-read card is not shown: the box is the same box, still typed in.
    expect(screen.queryByRole("alertdialog")).toBe(null);
    expect(screen.getByLabelText(BOX)).toBe(box);
    expect(box.value).toBe(TYPED);

    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(ask.textContent).not.toContain("You had typed nothing into it.");
    expect(
      (
        within(ask).getByLabelText(
          "Your unsent answer to: Which name?",
        ) as HTMLTextAreaElement
      ).value,
    ).toBe(TYPED);

    fireEvent.click(within(ask).getByRole("button", { name: "Keep it open" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBe(null));
    expect(screen.getByRole("dialog", { name: "Release name" })).toBe(panel);
    expect(screen.getByLabelText(BOX)).toBe(box);
    expect(box.value).toBe(TYPED);
  }, 15_000);

  /**
   * A card closed and opened again has no earlier card to hold against a
   * half-read one, so the card kept once it is gone holds no question. The
   * typed text is on the device all the same, and is what gets shown.
   */
  it("shows the stored text when the card was reopened onto a read without its thread, then left the board", async () => {
    const { panel, change, client } = await openAndType();
    const read = client.kanbanBoard as ReturnType<typeof vi.fn>;
    fireEvent.keyDown(panel, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Release name" })).toBe(null),
    );

    change((c) => ({ ...c, questions: [], comments: [], outcomes: [] }));
    // The board says so once the half-read card is the one on it.
    fireEvent.click(
      await screen.findByRole(
        "button",
        { name: "Open Release name" },
        NEXT_READ,
      ),
    );
    const reopened = await screen.findByRole("dialog", {
      name: "Release name",
    });
    expect(reopened.textContent).toContain("Questions (0)");
    // No question holds the text, and it is on the card all the same. With no
    // question to hold it against, nothing is said about whether it was sent.
    expect(reopened.textContent).toContain("Text kept from this card");
    expect(reopened.textContent).toContain("Its question is no longer shown.");
    expect(saysUnsent(reopened)).toBe(false);
    expect(
      (within(reopened).getByLabelText("Your kept text") as HTMLTextAreaElement)
        .value,
    ).toBe(TYPED);
    const readsBefore = read.mock.calls.length;

    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    // The card went straight from half-read to gone: no whole read between.
    expect(read.mock.calls.length).toBeGreaterThan(readsBefore);
    expect(kept.getItem(`hylla:field-draft:${answerDraftKey(CARD, Q)}`)).toBe(
      TYPED,
    );
    expect(ask.textContent).not.toContain("You had typed nothing into it.");
    expect(ask.textContent).toContain("What you typed is kept here to copy.");
    expect(ask.textContent).toContain("Its question is no longer shown.");
    expect(saysUnsent(ask)).toBe(false);
    const keptBox = within(ask).getByLabelText(
      "Your kept text",
    ) as HTMLTextAreaElement;
    expect(keptBox.value).toBe(TYPED);
    // Read-only, never disabled: a disabled box cannot be selected on iOS.
    expect(keptBox.readOnly).toBe(true);
    expect(keptBox.disabled).toBe(false);
    expect(
      within(ask).getByRole("button", { name: "Copy my text" }),
    ).toBeTruthy();

    // The card behind the question holds the same text once it is answered.
    fireEvent.click(within(ask).getByRole("button", { name: "Keep it open" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBe(null));
    const behind = within(reopened).getByLabelText(
      "Your kept text",
    ) as HTMLTextAreaElement;
    expect(behind.value).toBe(TYPED);
    expect(behind.readOnly).toBe(true);
    expect(behind.disabled).toBe(false);
    expect(
      within(reopened).getByRole("button", { name: "Copy my text" }),
    ).toBeTruthy();
    expect(saysUnsent(reopened)).toBe(false);
  }, 15_000);

  /**
   * Text whose question is gone may be an answer that did land. A card that
   * also holds text for an open question says "unsent" of that text alone.
   */
  it("claims nothing was unsent over text whose question is gone, beside text whose question is open", async () => {
    const GONE_Q = "hylla.work@main/question/k1-gone";
    kept.setItem(
      `hylla:field-draft:${answerDraftKey(CARD, GONE_Q)}`,
      "typed for a question now gone",
    );
    const { panel, change } = await openAndType();
    expect(panel.textContent).toContain("Text kept from this card");
    expect(panel.textContent).not.toMatch(UNSENT_CLAIM);

    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(ask.textContent).toContain("What you typed is kept here to copy.");
    expect(ask.textContent).not.toMatch(UNSENT_CLAIM);
    expect(
      within(ask)
        .getAllByRole("textbox")
        .map((box) => box.getAttribute("aria-label")),
    ).toEqual(["Your unsent answer to: Which name?", "Your kept text"]);
  }, 15_000);

  it("numbers several texts whose questions are gone, and calls none of them unsent", async () => {
    for (const gone of ["k1-gone-a", "k1-gone-b"]) {
      kept.setItem(
        `hylla:field-draft:${answerDraftKey(CARD, `hylla.work@main/question/${gone}`)}`,
        `typed for ${gone}`,
      );
    }
    const numbered = ["Your kept text, 1 of 2", "Your kept text, 2 of 2"];
    const { panel, box, change } = await openAndType();
    fireEvent.change(box, { target: { value: "" } });
    for (const name of numbered) {
      expect(within(panel).getByLabelText(name)).toBeTruthy();
    }
    expect(saysUnsent(panel)).toBe(false);

    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(
      within(ask)
        .getAllByRole("textbox")
        .map((kept) => kept.getAttribute("aria-label")),
    ).toEqual(numbered);
    expect(saysUnsent(ask)).toBe(false);
  }, 15_000);

  /**
   * A send that got no reply may have landed: an agent can take the answer
   * and archive its card before the next read. Nothing then says the text
   * was not sent.
   */
  it("claims nothing was unsent over text whose send got no reply, when the card then leaves the board", async () => {
    const { change, client } = await openAndType();
    (client.kanbanCardAnswer as ReturnType<typeof vi.fn>).mockRejectedValue(
      new HyllaClientError(
        "tauri",
        "invoke hylla_card_answer timed out after 10000ms",
        { timeoutMs: 10000 },
      ),
    );
    change(() => null);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send answer" }));
    });
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(client.kanbanCardAnswer).toHaveBeenCalledTimes(1);
    expect(ask.textContent).toContain("What you typed is kept here to copy.");
    expect(saysUnsent(ask)).toBe(false);
    expect(
      (
        within(ask).getByLabelText(
          "Your kept answer to: Which name?",
        ) as HTMLTextAreaElement
      ).value,
    ).toBe(TYPED);
  }, 15_000);

  it("throws text whose question is gone away on the reader's word, and no other text", async () => {
    const GONE_Q = "hylla.work@main/question/k1-gone";
    kept.setItem(
      `hylla:field-draft:${answerDraftKey(CARD, GONE_Q)}`,
      "typed for a question now gone",
    );
    const { panel, box } = await openAndType();
    fireEvent.click(
      within(panel).getByRole("button", { name: "Discard my text" }),
    );
    expect(
      kept.getItem(`hylla:field-draft:${answerDraftKey(CARD, GONE_Q)}`),
    ).toBe(null);
    expect(panel.textContent).not.toContain("Text kept from this card");
    expect(within(panel).queryByLabelText("Your kept text")).toBe(null);
    expect(kept.getItem(`hylla:field-draft:${answerDraftKey(CARD, Q)}`)).toBe(
      TYPED,
    );
    expect(box.value).toBe(TYPED);
  });

  /**
   * A store that throws has not said nothing is kept. Saying "you had typed
   * nothing" over it tells a reader their text is gone when it may not be.
   */
  it("says the kept text could not be read when the store throws, never that nothing was typed", async () => {
    const { change } = await openAndType();
    kept.key = () => {
      throw new Error("the store is locked");
    };
    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(ask.textContent).toContain(
      "Hylla could not read what you had typed.",
    );
    expect(ask.textContent).not.toContain("You had typed nothing into it.");
    expect(ask.textContent).not.toMatch(UNSENT_CLAIM);
    expect(within(ask).queryAllByRole("textbox")).toEqual([]);
  }, 15_000);

  /**
   * The other side of the same sentence: the reader is told they typed
   * nothing only when nothing worth copying is kept, and is never shown an
   * empty box to copy from.
   */
  it("says nothing was typed when the text was cleared before the card left the board", async () => {
    const { box, change } = await openAndType();
    fireEvent.change(box, { target: { value: "" } });
    expect(kept.length).toBe(0);
    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(ask.textContent).toContain("You had typed nothing into it.");
    expect(ask.textContent).not.toContain("What you typed was not sent.");
    expect(within(ask).queryAllByRole("textbox")).toEqual([]);
    expect(within(ask).queryByRole("button", { name: "Copy my text" })).toBe(
      null,
    );
  }, 15_000);

  it("says nothing was typed when only spaces are kept, and offers no blank box to copy", async () => {
    const { box, change } = await openAndType();
    fireEvent.change(box, { target: { value: "   " } });
    // Spaces are kept on the device like any text; they are not text to copy.
    expect(kept.getItem(`hylla:field-draft:${answerDraftKey(CARD, Q)}`)).toBe(
      "   ",
    );
    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(ask.textContent).toContain("You had typed nothing into it.");
    expect(ask.textContent).not.toContain("What you typed was not sent.");
    expect(within(ask).queryAllByRole("textbox")).toEqual([]);
  }, 15_000);

  it("offers no blank box on a card reopened without its thread, when only spaces are kept", async () => {
    const { panel, box, change } = await openAndType();
    fireEvent.change(box, { target: { value: "   " } });
    fireEvent.keyDown(panel, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Release name" })).toBe(null),
    );
    change((c) => ({ ...c, questions: [], comments: [], outcomes: [] }));
    fireEvent.click(
      await screen.findByRole(
        "button",
        { name: "Open Release name" },
        NEXT_READ,
      ),
    );
    const reopened = await screen.findByRole("dialog", {
      name: "Release name",
    });
    expect(reopened.textContent).toContain("Questions (0)");
    expect(reopened.textContent).not.toContain("Text kept from this card");
    expect(within(reopened).queryByLabelText("Your kept text")).toBe(null);
  }, 15_000);

  /**
   * The store holds every card's text on this device. A card whose id only
   * starts like this one's is another card, and its text is not this card's.
   */
  it("never shows text typed on another card, even one whose id starts the same", async () => {
    kept.setItem(
      `hylla:field-draft:${answerDraftKey(`${CARD}0`, Q)}`,
      "typed on card k10",
    );
    kept.setItem(
      `hylla:field-draft:${answerDraftKey("hylla.work@main/card/other", Q)}`,
      "typed on another card",
    );
    const { panel, box, change } = await openAndType();
    fireEvent.change(box, { target: { value: "" } });
    expect(panel.textContent).not.toContain("Text kept from this card");
    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(ask.textContent).toContain("You had typed nothing into it.");
    expect(within(ask).queryAllByRole("textbox")).toEqual([]);
    // The other cards' text is untouched, for the cards it was typed on.
    expect(kept.length).toBe(2);
  }, 15_000);

  it("does not take a field kept under a question for the answer typed to it", async () => {
    kept.setItem(
      `hylla:field-draft:${answerDraftKey(CARD, Q)}:note`,
      "kept one name deeper",
    );
    const { box, change } = await openAndType();
    fireEvent.change(box, { target: { value: "" } });
    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(ask.textContent).toContain("You had typed nothing into it.");
    expect(within(ask).queryAllByRole("textbox")).toEqual([]);
  }, 15_000);

  /** The card kept open after it left the board, the question about it answered. */
  async function keptOpen() {
    const opened = await openAndType();
    opened.change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    fireEvent.click(within(ask).getByRole("button", { name: "Keep it open" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBe(null));
    return opened;
  }

  /**
   * The desktop saves an answer to an archived card's question and refuses
   * one to a deleted card's, and the board tells the two apart for nobody.
   */
  it("says what an answer sent from a card off the board does, and still offers Send", async () => {
    const { panel } = await keptOpen();
    const notice = screen.getByTestId("kanban-card-gone");
    expect(notice.getAttribute("data-slot")).toBe("alert");
    expect(notice.getAttribute("role")).toBe("status");
    expect(notice.textContent).toBe(
      "This card is no longer on the board.Someone archived or deleted it.You can still send an answer.An archived card saves it.A deleted card refuses it, and your text stays here.",
    );
    expect(
      (
        within(panel).getByRole("button", {
          name: "Send answer",
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(false);
  }, 15_000);

  it("an answer an archived card saves is shown as sent, and its question no longer reads Open", async () => {
    const { panel, client } = await keptOpen();
    (client.kanbanCardAnswer as ReturnType<typeof vi.fn>).mockResolvedValue({
      answer_id: "hylla.work@main/answer/k1-q1",
      run_id: null,
      step_key: null,
      run_status: null,
    });
    await act(async () => {
      fireEvent.click(
        within(panel).getByRole("button", { name: "Send answer" }),
      );
    });
    expect(client.kanbanCardAnswer).toHaveBeenCalledWith(CARD, Q, TYPED);
    expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
      "Answer saved.",
    );
    const item = within(panel).getByRole("listitem", { name: "Which name?" });
    expect(item.getAttribute("data-question-open")).toBe("false");
    expect(item.textContent).toContain("Answered");
    expect(item.textContent).not.toContain("Open");
    expect(within(item).getByRole("list", { name: "Answer" }).textContent).toBe(
      `${TYPED}You`,
    );
    expect(screen.queryByLabelText(BOX)).toBe(null);
    expect(kept.length).toBe(0);
    // Nothing is left to send, so nothing is said about sending.
    expect(screen.getByTestId("kanban-card-gone").textContent).toBe(
      "This card is no longer on the board.Someone archived or deleted it.",
    );
    // Later reads of a board without the card change none of it.
    await new Promise((r) => setTimeout(r, POLL_INTERVAL_MS * 1.5));
    expect(
      within(panel).getByRole("listitem", { name: "Which name?" }).textContent,
    ).toContain("Answered");
  }, 15_000);

  it("an answer a deleted card refuses says why and keeps the text", async () => {
    const { panel, box, client } = await keptOpen();
    (client.kanbanCardAnswer as ReturnType<typeof vi.fn>).mockRejectedValue(
      new HyllaClientError(
        "http",
        `404 /card_answer: {"error":"no card \\"${CARD}\\" in work.db"}`,
        { status: 404 },
      ),
    );
    await act(async () => {
      fireEvent.click(
        within(panel).getByRole("button", { name: "Send answer" }),
      );
    });
    const alert = within(panel).getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Answer refused");
    expect(alert.textContent).toContain(`no card "${CARD}" in work.db`);
    expect(screen.getByLabelText(BOX)).toBe(box);
    expect(box.value).toBe(TYPED);
    expect(
      within(panel).getByRole("listitem", { name: "Which name?" }).textContent,
    ).toContain("Open");
  }, 15_000);

  it("closes the card only on the reader's own word, and keeps the text on the device", async () => {
    const { change } = await openAndType();
    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    fireEvent.click(
      within(ask).getByRole("button", { name: "Close the card" }),
    );
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Release name" })).toBe(null),
    );
    expect(kept.getItem(`hylla:field-draft:${answerDraftKey(CARD, Q)}`)).toBe(
      TYPED,
    );
  });

  it("the reader's own delete closes the card and asks nothing", async () => {
    const { panel, world, client } = await openAndType();
    (client.kanbanCardDelete as ReturnType<typeof vi.fn>).mockImplementation(
      async () => {
        // Off the board, and a read lands, before the delete's reply does.
        world.cards = [];
        await new Promise((r) => setTimeout(r, POLL_INTERVAL_MS * 1.5));
      },
    );
    fireEvent.click(within(panel).getByText("Delete this card"));
    fireEvent.click(within(panel).getByRole("button", { name: "Delete card" }));
    const confirm = await screen.findByRole("alertdialog");
    fireEvent.click(
      within(confirm).getByRole("button", { name: "Delete card" }),
    );
    await waitFor(
      () =>
        expect(screen.queryByRole("dialog", { name: "Release name" })).toBe(
          null,
        ),
      { timeout: POLL_INTERVAL_MS * 4 },
    );
    expect(
      screen.queryByRole("alertdialog", {
        name: "This card is no longer on the board",
      }),
    ).toBe(null);
    expect(screen.getByTestId("kanban-notice").textContent).toBe(
      "Deleted “Release name”.",
    );
  }, 15_000);
});
