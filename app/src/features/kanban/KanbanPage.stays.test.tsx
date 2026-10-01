// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { HyllaClient, KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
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
