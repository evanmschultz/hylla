// @vitest-environment jsdom

import { TEST_BOARD_SYNC } from "@/lib/boardSync.test-support";
import { installDeviceDrafts } from "@/lib/fieldDraft";
import {
  installUnopenedDrafts,
  keptTypedTexts,
  stubDraftStorage,
} from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import { HTTP_TIMEOUT_MS } from "@/lib/hylla/transport";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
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
import { wordsOf } from "./CardText.test-support";
import { pickCardAction } from "./cardActions.test-support";
import {
  type AnswerDesk,
  type DeleteDesk,
  replyDesktop,
} from "./desktop.test-support";
import { commentDraftKey } from "./KanbanCardDetail";
import KanbanPage from "./KanbanPage";
import { answerDraftKey } from "./keptText";
import { openPinnedBox } from "./pinnedBox.test-support";

/** The cadence the test desktop declares. */
const POLL_INTERVAL_MS = TEST_BOARD_SYNC.mark_poll_ms;

/**
 * AN OPEN CARD NEVER DISAPPEARS, AND ITS TYPED TEXT IS NEVER LOST, whoever
 * changes the board. Each case opens a card, types an answer without sending
 * it, then lets the next board read bring a change somebody else made.
 */

// The page and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`). Installed before
// any module loads: some ask the desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  // Until a test's own desktop answers, a command is refused, never null.
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

let kept: Storage;
beforeEach(() => {
  kept = stubDraftStorage();
});

/** How many typed texts the device keeps (`keptTypedTexts`). */
const keptTexts = keptTypedTexts;
afterEach(() => {
  cleanup();
  clearMocks();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

const CARD = "hylla.work@main/card/k1";
const Q = "hylla.work@main/question/k1-q1";
const BOX = "Your reply to: Which name?";
const TYPED = "Fjord, because it is short.";
/** Any wording that says a text was not sent, or did not reach the desktop. */
const UNSENT_CLAIM =
  /not sent|did not send|unsent|not arrive|does not show it|send it again/i;
/** Wording that says who closed a question, which the device cannot know. */
const WHO_CLOSED_CLAIM = /someone else/i;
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

type Edit = (card: KanbanFreeCard) => KanbanFreeCard | null;
/** Somebody else closing the question with words that are not the reader's. */
const withdrawn: Edit = (c) => ({
  ...c,
  questions: [
    {
      ...c.questions[0],
      answers: [{ id: "a1", author: "orchestrator", body: "Withdrawn." }],
    },
  ],
});
/** The card as a read holds it while its delete is being written. */
const threadless: Edit = (c) => ({
  ...c,
  questions: [],
  comments: [],
  outcomes: [],
});
/** Text on the device for a question of the card that the card never shows. */
function keepForGoneQuestion(name: string): void {
  kept.setItem(
    `hylla:field-draft:${answerDraftKey(CARD, `hylla.work@main/question/${name}`)}`,
    `typed for ${name}`,
  );
}
/** A desktop that never answers a send: the client gives up at its deadline. */
const NO_REPLY = () => new Promise(() => {});

/**
 * Runs the client's deadline on timers this test moves, real time still
 * flowing, so a send the desktop never answers can be waited out.
 */
function deadlinesOnTestTime(): void {
  vi.useFakeTimers({ shouldAdvanceTime: true });
}

/** Lets the client's deadline pass for a send the desktop never answered. */
async function waitOutTheSend(): Promise<void> {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS);
  });
}

/** A send made while the phone's link was down: it never left the phone. */
const LINK_DOWN = () => new RemoteNotConnected("hylla_card_answer");

function freeCard(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Release name",
    column: "backlog",
    branch: null,
    body: "The next build needs a name.",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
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
async function openAndType(card: KanbanFreeCard = freeCard()) {
  const world = { cards: [card] };
  // The desktop's side of each command, which a test may change.
  const read = vi.fn<() => unknown>(() => boardOf(world.cards));
  const answer = vi.fn<AnswerDesk>();
  const remove = vi.fn<DeleteDesk>();
  const { client, wrote, calls } = replyDesktop(answer, remove, {
    hylla_kanban_board: () => read(),
  });
  render(<KanbanPage client={client} />);
  fireEvent.click(
    await screen.findByRole("button", {
      name: "Open Release name, 1 open question, new",
    }),
  );
  const panel = await screen.findByRole("region", { name: "Release name" });
  // The box starts folded; the person opens it to write.
  openPinnedBox(panel);
  const box = (await screen.findByLabelText(BOX)) as HTMLTextAreaElement;
  fireEvent.change(box, { target: { value: TYPED } });
  expect(kept.getItem(`hylla:field-draft:${answerDraftKey(CARD, Q)}`)).toBe(
    TYPED,
  );
  /** Somebody else's change, a write that moves the mark, seen at the next read. */
  const change = (edit: Edit) => {
    const next = edit(world.cards[0] ?? freeCard());
    world.cards = next === null ? [] : [next];
    wrote();
  };
  return { panel, box, change, world, read, answer, remove, wrote, calls };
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
    // The pinned box stays on the question being typed for; the new one
    // offers its own Reply.
    expect(screen.getByLabelText(BOX)).toBe(box);
    expect(box.value).toBe(TYPED);
    expect(screen.queryByLabelText("Your reply to: And the icon?")).toBeNull();
    expect(
      within(
        within(panel).getByRole("listitem", { name: "And the icon?" }),
      ).getByRole("button", { name: "Reply" }),
    ).toBeTruthy();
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

  it("says a question was closed, and keeps the same box with the text", async () => {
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
      "This question was closed.Your text is kept here to copy.",
    );
    // The same element: focus, the keyboard under it and the text all stay.
    expect(screen.getByLabelText(BOX)).toBe(box);
    expect(box.value).toBe(TYPED);
    expect(box.disabled).toBe(false);
    expect(panel.textContent).toContain("Withdrawn.");
    expect(within(panel).queryByRole("button", { name: "Send reply" })).toBe(
      null,
    );
    expect(
      within(panel).getByRole("button", { name: "Copy my text" }),
    ).toBeTruthy();

    // Thrown away on the reader's word only, and then the box goes.
    fireEvent.click(
      within(panel).getByRole("button", { name: "Discard my text" }),
    );
    expect(keptTexts()).toBe(0);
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

  it("shows a refused copy as an error alert with the reason", async () => {
    vi.stubGlobal("navigator", {
      ...navigator,
      clipboard: {
        writeText: async () => {
          throw new DOMException("Write permission denied.", "NotAllowedError");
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
    const alert = within(panel).getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Couldn't copy.");
    expect(alert.textContent).toContain("Write permission denied.");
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
      () => expect(panel.textContent).toContain("Closed"),
      NEXT_READ,
    );
    expect(screen.queryByTestId("kanban-answer-closed")).toBe(null);
    expect(screen.queryByLabelText(BOX)).toBe(null);
    await waitFor(() => expect(keptTexts()).toBe(0));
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
    expect(ask.textContent).toContain("What you typed is kept here to copy.");
    const keptBox = within(ask).getByLabelText(
      "Your text for: Which name?",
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
    expect(screen.getByRole("region", { name: "Release name" })).toBe(panel);
    expect(screen.getByTestId("kanban-card-gone").textContent).toContain(
      "This card is no longer on the board.",
    );
    expect(screen.getByLabelText(BOX)).toBe(box);
    expect(box.value).toBe(TYPED);
    // Told once: later reads of the same board do not ask again.
    await new Promise((r) => setTimeout(r, POLL_INTERVAL_MS * 1.5));
    expect(screen.queryByRole("alertdialog")).toBe(null);
    expect(screen.getByRole("region", { name: "Release name" })).toBe(panel);
  }, 15_000);

  it("a card that left the board while open gives focus to the Columns button on the way back", async () => {
    const world = { cards: [freeCard()] };
    const { client, wrote } = replyDesktop(vi.fn<AnswerDesk>(), vi.fn(), {
      hylla_kanban_board: () => boardOf(world.cards),
    });
    render(<KanbanPage client={client} />);
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Open Release name, 1 open question, new",
      }),
    );
    const panel = await screen.findByRole("region", { name: "Release name" });
    // Someone else archives or deletes it: its tile leaves the board.
    world.cards = [];
    wrote();
    await within(panel).findByTestId("kanban-card-gone", undefined, NEXT_READ);
    fireEvent.click(within(panel).getByTestId("kanban-card-back"));
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-detail")).toBeNull(),
    );
    expect(document.activeElement).toBe(
      screen.getByTestId("kanban-columns-open"),
    );
  }, 15_000);

  it("names kept text by its question's words, a link by its label", async () => {
    const { change } = await openAndType();
    change((c) => ({
      ...c,
      questions: [
        {
          ...c.questions[0],
          title: "Which [name](./ref/n1)?",
          links: [{ key: "n1", target: { kind: "card", id: CARD } }],
        },
      ],
    }));
    await waitFor(
      () => expect(screen.getByRole("link", { name: "name" })).toBeTruthy(),
      NEXT_READ,
    );
    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(
      within(ask).getByLabelText("Your text for: Which name?"),
    ).toBeTruthy();
    expect(ask.textContent).not.toContain("./ref/");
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
    expect(ask.textContent).not.toContain("Nothing you typed is kept here.");
    expect(ask.textContent).toContain("What you typed is kept here to copy.");
    expect(
      (
        within(ask).getByLabelText(
          "Your text for: Which name?",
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
    const { panel, box, change, read } = await openAndType();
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
    expect(ask.textContent).not.toContain("Nothing you typed is kept here.");
    expect(
      (
        within(ask).getByLabelText(
          "Your text for: Which name?",
        ) as HTMLTextAreaElement
      ).value,
    ).toBe(TYPED);

    fireEvent.click(within(ask).getByRole("button", { name: "Keep it open" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBe(null));
    expect(screen.getByRole("region", { name: "Release name" })).toBe(panel);
    expect(screen.getByLabelText(BOX)).toBe(box);
    expect(box.value).toBe(TYPED);
  }, 15_000);

  /**
   * A card closed and opened again has no earlier card to hold against a
   * half-read one, so the card kept once it is gone holds no question. The
   * typed text is on the device all the same, and is what gets shown.
   */
  it("a card closed and opened again unchanged shows its thread and typed text, with no second read", async () => {
    const { panel, calls } = await openAndType({
      ...freeCard(),
      touched_seq: 7,
    });
    expect(calls("hylla_kanban_card")).toHaveLength(1);
    fireEvent.keyDown(panel, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByRole("region", { name: "Release name" })).toBe(null),
    );

    fireEvent.click(screen.getByRole("button", { name: /^Open Release name/ }));

    const reopened = screen.getByRole("region", { name: "Release name" });
    await waitFor(() =>
      expect(reopened.getAttribute("data-thread-loaded")).toBe("true"),
    );
    expect(within(reopened).getByTestId("kanban-questions")).toBeTruthy();
    openPinnedBox(reopened);
    const box = (await within(reopened).findByLabelText(
      BOX,
    )) as HTMLTextAreaElement;
    expect(box.value).toBe(TYPED);
    // Polls go on while it is open; none reads the unchanged card again.
    await act(async () => {
      await new Promise((r) => setTimeout(r, POLL_INTERVAL_MS * 1.5));
    });
    expect(calls("hylla_kanban_card")).toHaveLength(1);
  }, 15_000);

  it("shows the stored text when the card was reopened onto a read without its thread, then left the board", async () => {
    const { panel, change, read } = await openAndType();
    fireEvent.keyDown(panel, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByRole("region", { name: "Release name" })).toBe(null),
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
    const reopened = await screen.findByRole("region", {
      name: "Release name",
    });
    // The read without its thread: no question and no comment shown.
    expect(within(reopened).queryByTestId("kanban-questions")).toBeNull();
    expect(reopened.textContent).not.toContain("Comments (");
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
    expect(ask.textContent).not.toContain("Nothing you typed is kept here.");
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

  it("names text whose question is open by its question, beside text whose question is gone", async () => {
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
    ).toEqual(["Your text for: Which name?", "Your kept text"]);
  }, 15_000);

  it("numbers several texts whose questions are gone", async () => {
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

  it("shows text whose send got no reply, when the card then leaves the board", async () => {
    const { change, answer } = await openAndType();
    deadlinesOnTestTime();
    answer.mockImplementation(NO_REPLY);
    change(() => null);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    await waitOutTheSend();
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(answer).toHaveBeenCalledTimes(1);
    expect(ask.textContent).toContain("What you typed is kept here to copy.");
    expect(saysUnsent(ask)).toBe(false);
    expect(
      (
        within(ask).getByLabelText(
          "Your text for: Which name?",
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
   * A store that throws, or is not there, has not said nothing is kept, and
   * has not said anything was typed either. Only that it could not be asked
   * is known.
   */
  it.each([
    ["did not open", () => installUnopenedDrafts("the store is locked")],
    ["is not there", async () => installDeviceDrafts(null)],
  ])(
    "says only that it could not check, when the store %s",
    async (_how, breakStore) => {
      const { change } = await openAndType();
      await act(breakStore);
      change(() => null);
      const ask = await screen.findByRole(
        "alertdialog",
        { name: "This card is no longer on the board" },
        NEXT_READ,
      );
      expect(
        within(ask).getByText(/Someone archived or deleted it/).textContent,
      ).toBe(
        "Someone archived or deleted it while you had it open.Hylla could not check for text you typed.",
      );
      expect(within(ask).queryAllByRole("textbox")).toEqual([]);
    },
    15_000,
  );

  /**
   * The other side of the same sentence: the reader is told they typed
   * nothing only when nothing worth copying is kept, and is never shown an
   * empty box to copy from.
   */
  it("says nothing was typed when the text was cleared before the card left the board", async () => {
    const { box, change } = await openAndType();
    fireEvent.change(box, { target: { value: "" } });
    expect(keptTexts()).toBe(0);
    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(ask.textContent).toContain("Nothing you typed is kept here.");
    expect(ask.textContent).not.toContain("What you typed");
    expect(within(ask).queryAllByRole("textbox")).toEqual([]);
    expect(within(ask).queryByRole("button", { name: "Copy my text" })).toBe(
      null,
    );
  }, 15_000);

  it("says a comment typed is kept to copy when the card leaves the board, never that nothing was", async () => {
    const { box, change } = await openAndType();
    fireEvent.change(box, { target: { value: "" } });
    // A comment typed on this card, kept on the device as its box keeps it.
    kept.setItem(
      `hylla:field-draft:${commentDraftKey(CARD)}`,
      "A comment for the card",
    );
    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(ask.textContent).not.toContain("Nothing you typed is kept here.");
    expect(ask.textContent).toContain("What you typed is kept here to copy.");
  }, 15_000);

  it("says nothing was typed when the comment kept is only spaces", async () => {
    const { box, change } = await openAndType();
    fireEvent.change(box, { target: { value: "" } });
    kept.setItem(`hylla:field-draft:${commentDraftKey(CARD)}`, "   ");
    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(ask.textContent).toContain("Nothing you typed is kept here.");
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
    expect(ask.textContent).toContain("Nothing you typed is kept here.");
    expect(ask.textContent).not.toContain("What you typed");
    expect(within(ask).queryAllByRole("textbox")).toEqual([]);
  }, 15_000);

  it("offers no blank box on a card reopened without its thread, when only spaces are kept", async () => {
    const { panel, box, change } = await openAndType();
    fireEvent.change(box, { target: { value: "   " } });
    fireEvent.keyDown(panel, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByRole("region", { name: "Release name" })).toBe(null),
    );
    change((c) => ({ ...c, questions: [], comments: [], outcomes: [] }));
    fireEvent.click(
      await screen.findByRole(
        "button",
        { name: "Open Release name" },
        NEXT_READ,
      ),
    );
    const reopened = await screen.findByRole("region", {
      name: "Release name",
    });
    // The read without its thread: no question and no comment shown.
    expect(within(reopened).queryByTestId("kanban-questions")).toBeNull();
    expect(reopened.textContent).not.toContain("Comments (");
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
    expect(ask.textContent).toContain("Nothing you typed is kept here.");
    expect(within(ask).queryAllByRole("textbox")).toEqual([]);
    // The other cards' text is untouched, for the cards it was typed on.
    expect(keptTexts()).toBe(2);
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
    expect(ask.textContent).toContain("Nothing you typed is kept here.");
    expect(within(ask).queryAllByRole("textbox")).toEqual([]);
  }, 15_000);

  /**
   * Nothing on the device can tell whether kept text reached the desktop: a
   * send that got no reply may have landed, and a question that is gone may
   * have taken an answer first. So no ordering says it was not sent.
   */
  it.each<[string, () => Promise<void>]>([
    [
      "typed for an open question",
      async () => {
        const { change } = await openAndType();
        change(() => null);
      },
    ],
    [
      "stranded on a question someone else closed",
      async () => {
        const { panel, change } = await openAndType();
        change(withdrawn);
        await screen.findByTestId("kanban-answer-closed", undefined, NEXT_READ);
        expect(saysUnsent(panel)).toBe(false);
        change(() => null);
      },
    ],
    [
      "on a card read without its thread just before",
      async () => {
        const { change, read } = await openAndType();
        const asked = read.mock.calls.length;
        change(threadless);
        await waitFor(
          () => expect(read.mock.calls.length).toBeGreaterThan(asked),
          NEXT_READ,
        );
        change(() => null);
      },
    ],
    [
      "on a card reopened onto a read without its thread",
      async () => {
        const { panel, change } = await openAndType();
        fireEvent.keyDown(panel, { key: "Escape" });
        await waitFor(() =>
          expect(screen.queryByRole("region", { name: "Release name" })).toBe(
            null,
          ),
        );
        change(threadless);
        fireEvent.click(
          await screen.findByRole(
            "button",
            { name: "Open Release name" },
            NEXT_READ,
          ),
        );
        const reopened = await screen.findByRole("region", {
          name: "Release name",
        });
        expect(within(reopened).getByLabelText("Your kept text")).toBeTruthy();
        expect(saysUnsent(reopened)).toBe(false);
        change(() => null);
      },
    ],
    [
      "for a question that is gone, beside text for an open one",
      async () => {
        keepForGoneQuestion("k1-gone");
        const { panel, change } = await openAndType();
        expect(saysUnsent(panel)).toBe(false);
        change(() => null);
      },
    ],
    [
      "for two questions that are gone",
      async () => {
        keepForGoneQuestion("k1-gone-a");
        keepForGoneQuestion("k1-gone-b");
        const { panel, change } = await openAndType();
        expect(saysUnsent(panel)).toBe(false);
        change(() => null);
      },
    ],
    [
      "sent, with no reply",
      async () => {
        const { change, answer } = await openAndType();
        deadlinesOnTestTime();
        answer.mockImplementation(NO_REPLY);
        change(() => null);
        await act(async () => {
          fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
        });
        await waitOutTheSend();
      },
    ],
    [
      "sent with no reply, then changed",
      async () => {
        const { panel, box, change, answer } = await openAndType();
        deadlinesOnTestTime();
        answer.mockImplementation(NO_REPLY);
        await act(async () => {
          fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
        });
        await waitOutTheSend();
        // The box is locked until a read shows the board lacks the answer.
        await within(panel).findByRole("alert", undefined, NEXT_READ);
        fireEvent.change(box, { target: { value: `${TYPED} Or Lagom.` } });
        expect(box.value).toBe(`${TYPED} Or Lagom.`);
        change(() => null);
      },
    ],
    [
      "sent with no reply, then sent again with the link down",
      async () => {
        const { panel, change, answer } = await openAndType();
        deadlinesOnTestTime();
        answer.mockImplementationOnce(NO_REPLY).mockRejectedValue(LINK_DOWN());
        await act(async () => {
          fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
        });
        await waitOutTheSend();
        await within(panel).findByRole("alert", undefined, NEXT_READ);
        await act(async () => {
          fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
        });
        expect(answer).toHaveBeenCalledTimes(2);
        // The second send never left; the first, of the same text, may have.
        expect(within(panel).getByRole("alert").textContent).toContain(
          "can't reach your computer",
        );
        change(() => null);
      },
    ],
    [
      "sent with no reply, and the board could not be read to check",
      async () => {
        const { panel, change, read, answer, world } = await openAndType();
        deadlinesOnTestTime();
        answer.mockImplementation(NO_REPLY);
        await act(async () => {
          fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
        });
        // The board polls on its own clock, so a read may land at any moment:
        // every read fails from here, the one after the deadline included.
        read.mockImplementation(() => {
          throw { error: "store locked" };
        });
        await waitOutTheSend();
        // The reply's own alert; the card says the board is unavailable too.
        await waitFor(() => {
          const reply = within(panel)
            .getAllByRole("alert")
            .find((a) => a.textContent?.startsWith("No response yet"));
          expect(reply?.textContent).toContain(
            "Board read failed: store locked",
          );
        }, NEXT_READ);
        read.mockImplementation(() => boardOf(world.cards));
        change(() => null);
      },
    ],
    [
      "sent with no reply, changed, and the first send then landed",
      async () => {
        const { panel, box, change, answer } = await openAndType();
        deadlinesOnTestTime();
        answer.mockImplementation(NO_REPLY);
        await act(async () => {
          fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
        });
        await waitOutTheSend();
        await within(panel).findByRole("alert", undefined, NEXT_READ);
        fireEvent.change(box, { target: { value: `${TYPED} Or Lagom.` } });
        change((c) => ({
          ...c,
          questions: [
            {
              ...c.questions[0],
              answers: [{ id: "a1", author: "developer", body: TYPED }],
            },
          ],
        }));
        // The reader's own answer, shown above the box their newer text is in.
        await screen.findByTestId("kanban-answer-closed", undefined, NEXT_READ);
        expect(saysUnsent(panel)).toBe(false);
        expect(panel.textContent).not.toMatch(WHO_CLOSED_CLAIM);
        change(() => null);
      },
    ],
  ])(
    "never says kept text was not sent: text %s",
    async (_which, leave) => {
      await leave();
      const ask = await screen.findByRole(
        "alertdialog",
        { name: "This card is no longer on the board" },
        NEXT_READ,
      );
      expect(ask.textContent).toContain("What you typed is kept here to copy.");
      expect(within(ask).getAllByRole("textbox").length).toBeGreaterThan(0);
      expect(saysUnsent(ask)).toBe(false);
      // The card kept open behind it says no more than the question about it.
      fireEvent.click(
        within(ask).getByRole("button", { name: "Keep it open" }),
      );
      await waitFor(() => expect(screen.queryByRole("alertdialog")).toBe(null));
      expect(screen.getByTestId("kanban-card-gone")).toBeTruthy();
      expect(saysUnsent(document.body)).toBe(false);
      expect(document.body.textContent).not.toMatch(WHO_CLOSED_CLAIM);
    },
    15_000,
  );

  /**
   * A send the desktop saved leaves nothing kept, and the reader did type.
   * So the card leaving says what is kept, never what was typed.
   */
  it("does not say nothing was typed, when the typed answer was sent and saved before the card left", async () => {
    const { change, answer } = await openAndType();
    answer.mockResolvedValue({
      answer_id: "hylla.work@main/answer/k1-q1",
      run_id: null,
      step_key: null,
      run_status: null,
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    expect(keptTexts()).toBe(0);
    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    expect(
      within(ask).getByText(/Someone archived or deleted it/).textContent,
    ).toBe(
      "Someone archived or deleted it while you had it open.Nothing you typed is kept here.",
    );
    expect(ask.textContent).not.toMatch(/typed nothing/i);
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
  it("explains archived and deleted replies without promising Send before deletion is known", async () => {
    const { panel } = await keptOpen();
    const notice = screen.getByTestId("kanban-card-gone");
    expect(notice.getAttribute("data-slot")).toBe("alert");
    expect(notice.getAttribute("role")).toBe("status");
    expect(notice.textContent).toBe(
      "This card is no longer on the board.Someone archived or deleted it.An archived card can still save a reply.A deleted card cannot. Your text stays here.",
    );
    expect(
      (
        within(panel).getByRole("button", {
          name: "Send reply",
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(false);
  }, 15_000);

  it("an answer an archived card saves is shown as sent, and its question no longer reads Open", async () => {
    const { panel, answer } = await keptOpen();
    answer.mockResolvedValue({
      answer_id: "hylla.work@main/answer/k1-q1",
      run_id: null,
      step_key: null,
      run_status: null,
    });
    await act(async () => {
      fireEvent.click(
        within(panel).getByRole("button", { name: "Send reply" }),
      );
    });
    expect(answer).toHaveBeenCalledWith(CARD, Q, TYPED, ["orchestrator"]);
    expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
      "Reply saved.",
    );
    const item = within(panel).getByRole("listitem", { name: "Which name?" });
    expect(item.getAttribute("data-question-open")).toBe("false");
    expect(item.textContent).toContain("Closed");
    expect(item.textContent).not.toContain("Open");
    // Who wrote it leads, on the line its fold arrow ends; a desktop that
    // names no person leaves the reader's own word for it. Where it went
    // follows, under the text.
    const leads = `YouTime not kept${TYPED}Not delivered to orchestrator`;
    expect(
      wordsOf(within(item).getByRole("list", { name: "Replies" })).slice(
        0,
        leads.length,
      ),
    ).toBe(leads);
    expect(screen.queryByLabelText(BOX)).toBe(null);
    expect(keptTexts()).toBe(0);
    // Nothing is left to send, so nothing is said about sending.
    expect(screen.getByTestId("kanban-card-gone").textContent).toBe(
      "This card is no longer on the board.Someone archived or deleted it.",
    );
    // Later reads of a board without the card change none of it.
    await new Promise((r) => setTimeout(r, POLL_INTERVAL_MS * 1.5));
    expect(
      within(panel).getByRole("listitem", { name: "Which name?" }).textContent,
    ).toContain("Closed");
  }, 15_000);

  it("an answer a deleted card refuses says why and keeps the text", async () => {
    const { panel, box, answer } = await keptOpen();
    answer.mockRejectedValue({ error: `no card "${CARD}" in work.db` });
    await act(async () => {
      fireEvent.click(
        within(panel).getByRole("button", { name: "Send reply" }),
      );
    });
    const alert = within(panel).getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Reply refused");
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
    fireEvent.click(within(ask).getByRole("button", { name: "Close card" }));
    await waitFor(() =>
      expect(screen.queryByRole("region", { name: "Release name" })).toBe(null),
    );
    expect(kept.getItem(`hylla:field-draft:${answerDraftKey(CARD, Q)}`)).toBe(
      TYPED,
    );
  });

  it("the reader's own delete closes the card and asks nothing", async () => {
    const { panel, world, remove } = await openAndType();
    remove.mockImplementation(async () => {
      // Off the board, and a read lands, before the delete's reply does.
      world.cards = [];
      await new Promise((r) => setTimeout(r, POLL_INTERVAL_MS * 1.5));
    });
    await pickCardAction("Delete…", panel);
    const confirm = await screen.findByRole("alertdialog");
    fireEvent.click(
      within(confirm).getByRole("button", { name: "Delete card" }),
    );
    await waitFor(
      () =>
        expect(screen.queryByRole("region", { name: "Release name" })).toBe(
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

  it("a refused delete stops saying the card is still here once it leaves the board", async () => {
    const { panel, change, remove } = await openAndType();
    const REFUSED =
      "This card changed while it was being deleted (someone added to or removed from its thread), so it is still here. Nothing was lost. Delete it again.";
    remove.mockRejectedValue({ error: REFUSED });
    await pickCardAction("Delete…", panel);
    const confirm = await screen.findByRole("alertdialog");
    await act(async () => {
      fireEvent.click(
        within(confirm).getByRole("button", { name: "Delete card" }),
      );
    });
    const refused = await within(panel).findByTestId(
      "kanban-card-actions-error",
    );
    expect(refused.textContent).toContain(REFUSED);
    // Deleted on another device as it stands: the refusal no longer holds.
    change(() => null);
    const ask = await screen.findByRole(
      "alertdialog",
      { name: "This card is no longer on the board" },
      NEXT_READ,
    );
    fireEvent.click(within(ask).getByRole("button", { name: "Keep it open" }));
    await within(panel).findByTestId("kanban-card-gone");
    expect(within(panel).queryByTestId("kanban-card-actions-error")).toBe(null);
    expect(panel.textContent).not.toContain("it is still here");
  }, 15_000);
});
