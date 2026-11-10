// @vitest-environment jsdom

import { BoardReader } from "@/lib/boardReader";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type {
  HyllaClient,
  KanbanCard,
  KanbanColumn,
  KanbanFreeCard,
} from "@/lib/hylla";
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
import { emptyBoard } from "./boardDraft.test-support";
import { pickCardAction } from "./cardActions.test-support";
import { type Answer, desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

function boardCard(over: Partial<KanbanFreeCard> = {}): KanbanFreeCard {
  return {
    id: "hylla.work@main/card/rawcard",
    title: "Choose a release name",
    column: "waiting_on_human",
    branch: null,
    body: "Choose between Fjord and Lagom.",
    version: "v1",
    author: "developer",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
    to: ["lead"],
    ...over,
  };
}

function show(
  card: KanbanCard | KanbanFreeCard,
  answers: Record<string, Answer> = {},
) {
  const d = desktop(answers);
  const view = (shown: KanbanCard | KanbanFreeCard) => (
    <KanbanCardDetail
      card={shown}
      person={shown.author}
      recipientsDefault={["lead"]}
      participants={["lead", "planner"]}
      client={d.client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />
  );
  const rendered = render(view(card));
  return {
    d,
    rerender: (next: KanbanCard | KanbanFreeCard) =>
      rendered.rerender(view(next)),
  };
}

describe("the selected raw-card boundaries", () => {
  it.each([
    "draft",
    "review-release",
  ])("names a run card by its step %s, without board-only editors", (step_key) => {
    const card: KanbanCard = {
      id: `hylla.work@main/card/r1:${step_key}`,
      run_id: "r1",
      step_key,
      column: "review",
      author: "runtime",
      created_seq: 1,
      topped_seq: 1,
      updated_seq: 4,
      comments: [
        {
          id: "hylla.work@main/comment/c1",
          author: "planner",
          body: "looks close",
        },
      ],
      questions: [],
      outcomes: [],
    };
    show(card);
    const panel = screen.getByRole("region", { name: step_key });
    const toggle = within(panel).getByRole("button", { name: step_key });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(
      within(panel).getByRole("heading", { name: step_key, level: 2 }),
    ).toBeTruthy();
    expect(
      panel.querySelector('[data-slot="card-description"]')?.textContent,
    ).toContain("Run r1");
    expect(
      within(panel).queryByRole("button", { name: "Edit title and text" }),
    ).toBeNull();
    expect(
      within(panel).queryByRole("button", {
        name: "Change who gets this card",
      }),
    ).toBeNull();
    expect(within(panel).queryByTestId("kanban-card-details")).toBeNull();
  });

  // A run card has no body, and comparing a question against a missing body
  // would throw while drawing it: the card's words must be null, not undefined.
  it("draws a run card's question, which has no card text to compare with", () => {
    const id = "hylla.work@main/question/run";
    const card: KanbanCard = {
      id: "hylla.work@main/card/r1:review-release",
      run_id: "r1",
      step_key: "review-release",
      column: "review",
      author: "runtime",
      created_seq: 1,
      topped_seq: 1,
      updated_seq: 4,
      comments: [],
      questions: [
        {
          id,
          author: "planner",
          title: null,
          body: "Which step goes first?",
          caused_by: null,
          answers: [],
        },
      ],
      outcomes: [],
    };
    show(card);
    const panel = screen.getByRole("region", { name: "review-release" });
    expect(
      panel.querySelector(`[data-question-id="${id}"]`)?.textContent,
    ).toContain("Which step goes first?");
  });

  it.each([
    undefined,
    "not-the-board-title",
  ])("keeps the board title and shows its acknowledged edit before a board read: step_key=%s", async (step_key) => {
    const card = { ...boardCard(), step_key };
    const renamed = "A confirmed release name";
    const { d } = show(card, {
      hylla_card_edit: () => ({
        card_id: card.id,
        column: card.column,
        version: "v2",
        archived: false,
      }),
    });
    const panel = screen.getByRole("region", { name: card.title });
    fireEvent.click(within(panel).getByRole("button", { name: card.title }));
    expect(
      within(panel).getByRole("heading", { name: card.title, level: 2 }),
    ).toBeTruthy();
    fireEvent.click(
      within(panel).getByRole("button", { name: "Edit title and text" }),
    );
    const dialog = screen.getByRole("dialog", { name: "Title and text" });
    fireEvent.change(within(dialog).getByLabelText("Title"), {
      target: { value: renamed },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    expect(d.calls("hylla_card_edit")).toEqual([
      {
        request: { card_id: card.id, card_version: "v1", title: renamed },
      },
    ]);
    expect(screen.queryByRole("dialog", { name: "Title and text" })).toBeNull();
    const renamedPanel = screen.getByRole("region", { name: renamed });
    expect(
      within(renamedPanel).getByRole("button", { name: renamed }),
    ).toBeTruthy();
    expect(
      within(renamedPanel).getByRole("heading", { name: renamed, level: 2 }),
    ).toBeTruthy();
    expect(screen.queryByRole("region", { name: card.title })).toBeNull();
  });

  it.each([
    false,
    true,
  ])("resets Details to the next card's own policy after a manual toggle: comment=%s", (hasComment) => {
    const first = boardCard({
      comments: hasComment
        ? [
            {
              id: "hylla.work@main/comment/first",
              author: "planner",
              body: "First comment.",
            },
          ]
        : [],
    });
    const next = boardCard({
      id: "hylla.work@main/card/another",
      title: "Another decision",
      body: "The next card's own details.",
      comments: hasComment
        ? [
            {
              id: "hylla.work@main/comment/next",
              author: "planner",
              body: "Next comment.",
            },
          ]
        : [],
    });
    const { rerender } = show(first);
    const firstDetails = screen.getByTestId("kanban-card-details");
    const firstToggle = within(firstDetails).getByRole("button", {
      name: hasComment ? "Show details" : "Hide details",
    });
    expect(firstToggle.getAttribute("aria-expanded")).toBe(String(!hasComment));
    fireEvent.click(firstToggle);
    expect(firstToggle.getAttribute("aria-expanded")).toBe(String(hasComment));
    rerender(next);
    const details = screen.getByTestId("kanban-card-details");
    const toggle = within(details).getByRole("button", {
      name: hasComment ? "Show details" : "Hide details",
    });
    expect(toggle.getAttribute("aria-expanded")).toBe(String(!hasComment));
    expect(
      within(details).getByText(next.body).closest("[hidden]") !== null,
    ).toBe(hasComment);
    expect(within(details).queryByText(first.body)).toBeNull();
  });

  it("offers the recipient editor for an accepted board card with its header open", () => {
    const card = boardCard();
    show(card);
    const panel = screen.getByRole("region", { name: card.title });
    fireEvent.click(within(panel).getByRole("button", { name: card.title }));
    expect(
      within(panel).getByRole("button", { name: "Edit title and text" }),
    ).toBeTruthy();
    fireEvent.click(
      within(panel).getByRole("button", { name: "Change who gets this card" }),
    );
    const dialog = screen.getByRole("dialog", { name: "Who gets this card" });
    expect(
      within(dialog).getByRole("checkbox", { name: "planner" }),
    ).toBeTruthy();
  });

  it("renders a matching open question once and names its reply after the card", async () => {
    const card = boardCard();
    card.questions = [
      {
        id: "hylla.work@main/question/rawcard",
        author: "planner",
        title: card.title,
        body: card.body,
        caused_by: null,
        answers: [],
      },
    ];
    show(card);
    const panel = screen.getByRole("region", { name: card.title });
    await within(panel).findByText(card.body);
    expect(within(panel).getAllByText(card.title)).toHaveLength(1);
    expect(within(panel).getAllByText(card.body)).toHaveLength(1);
    expect(within(panel).getAllByText("Details")).toHaveLength(1);
    const question = within(panel).getByRole("listitem", { name: card.title });
    expect(question.dataset.questionId).toBe(card.questions[0].id);
    expect(within(question).queryByText("Full question")).toBeNull();
    expect(
      within(question).queryByRole("button", {
        name: /^(Show|Hide) question by/,
      }),
    ).toBeNull();
    openPinnedBox(panel);
    expect(
      within(panel).getByRole("textbox", {
        name: `Your reply to: ${card.title}`,
      }),
    ).toBeTruthy();
    expect(within(panel).getAllByRole("textbox")).toHaveLength(1);
  });

  it.each([
    false,
    true,
  ])("starts nonblank Details open only when there is no comment: comment=%s", (hasComment) => {
    const card = boardCard({
      comments: hasComment
        ? [
            {
              id: "hylla.work@main/comment/latest",
              author: "planner",
              body: "The latest comment.",
            },
          ]
        : [],
    });
    show(card);
    const details = screen.getByTestId("kanban-card-details");
    const toggle = within(details).getByRole("button", {
      name: hasComment ? "Show details" : "Hide details",
    });
    expect(toggle.getAttribute("aria-expanded")).toBe(String(!hasComment));
    expect(
      within(details).getByText(card.body).closest("[hidden]") !== null,
    ).toBe(hasComment);
    if (hasComment) {
      expect(
        screen.getByText("The latest comment.").closest("[hidden]"),
      ).toBeNull();
    }
  });
});

const COLUMNS: KanbanColumn[] = [
  { name: "todo", label: "To do", position: 0 },
  { name: "done", label: "Done", position: 1 },
];
const STALE_WORDS =
  "the card's text changed since it was read, so it was not changed; reload and try again";

function mountCard(
  first: KanbanFreeCard,
  client: HyllaClient,
  boardCards: KanbanFreeCard[] = [],
) {
  const view = (shown: KanbanFreeCard) => (
    <KanbanCardDetail
      card={shown}
      person={shown.author}
      recipientsDefault={["lead"]}
      participants={["lead", "planner"]}
      columns={COLUMNS}
      boardCards={boardCards}
      client={client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />
  );
  const rendered = render(view(first));
  fireEvent.click(screen.getByTestId("kanban-card-head-toggle"));
  return (next: KanbanFreeCard) => rendered.rerender(view(next));
}

const openText = () => {
  fireEvent.click(screen.getByRole("button", { name: "Edit title and text" }));
  return screen.getByRole("dialog", { name: "Title and text" });
};
const openNames = () => {
  fireEvent.click(
    screen.getByRole("button", { name: "Change who gets this card" }),
  );
  return screen.getByRole("dialog", { name: "Who gets this card" });
};
const press = (dialog: HTMLElement, name: string) =>
  act(async () => {
    fireEvent.click(within(dialog).getByRole("button", { name }));
  });
const typeIn = (dialog: HTMLElement, label: string, value: string) =>
  fireEvent.change(within(dialog).getByLabelText(label), {
    target: { value },
  });
const valueIn = (dialog: HTMLElement, label: string) =>
  (within(dialog).getByLabelText(label) as HTMLInputElement).value;
const toggleName = (dialog: HTMLElement, name: string) =>
  fireEvent.click(within(dialog).getByRole("checkbox", { name }));
const isTicked = (dialog: HTMLElement, name: string) =>
  (within(dialog).getByRole("checkbox", { name }) as HTMLInputElement).checked;
const statusSays = (words: string) =>
  waitFor(() =>
    expect(screen.getByTestId("kanban-answer-status").textContent).toBe(words),
  );
const headTitle = () =>
  screen.getByTestId("kanban-card-head-toggle").textContent;
const family = () =>
  document.querySelector('[data-slot="card-description"]')?.textContent;
const sent = (d: { calls: (cmd: string) => Record<string, unknown>[] }) =>
  d.calls("hylla_card_edit").map((c) => c.request);

/**
 * The real reader over a desktop that holds one card and checks each write
 * against its version, as the desktop does: an editor opened from an old
 * version is refused here too, not merely asserted about.
 */
function readerDesk(start: KanbanFreeCard) {
  let at = 1;
  const wholeOf = (card: KanbanFreeCard) => ({
    card: null,
    free_card: { ...card, thread_held: true },
  });
  const world: {
    card: KanbanFreeCard;
    /** What the board read says, when it is older than the card. */
    read: KanbanFreeCard | null;
    whole: () => unknown;
  } = {
    card: start,
    read: null,
    whole: () => wholeOf(world.card),
  };
  const write = (fields: Partial<KanbanFreeCard>) => {
    at += 1;
    world.card = {
      ...world.card,
      ...fields,
      version: `v${at}`,
      touched_seq: at,
      updated_seq: at,
    };
    return {
      card_id: world.card.id,
      column: world.card.column,
      version: world.card.version,
      archived: false,
    };
  };
  const checked = (request: unknown): Partial<KanbanFreeCard> => {
    type Asked = Partial<KanbanFreeCard> & {
      card_id: string;
      card_version: string;
    };
    const { card_id: _id, card_version, ...fields } = request as Asked;
    if (card_version !== world.card.version) throw STALE_WORDS;
    return fields;
  };
  const d = desktop({
    hylla_kanban_board: () => ({
      ...emptyBoard(),
      columns: COLUMNS,
      free_cards: [world.read ?? world.card],
    }),
    hylla_kanban_card: () => world.whole(),
    hylla_card_move: ({ request }) => write(checked(request)),
    hylla_card_edit: ({ request }) => write(checked(request)),
  });
  const reader = new BoardReader(d.client);
  const shown = () => {
    const card = reader.current.board?.free_cards[0];
    if (card === undefined) throw new Error("the reader holds no card");
    return card;
  };
  return {
    d,
    world,
    write,
    reader,
    shown,
    /** Reads the board through the real reader. */
    read: () =>
      act(async () => {
        expect(await reader.refresh()).toBe(true);
      }),
    /** Opens the card as the page does, and waits for its whole read. */
    holdOpen: async () => {
      reader.hold(start.id);
      await waitFor(() => expect(shown().thread_held).toBe(true));
    },
    /**
     * Keeps the next whole read on its way. Landing it answers with the card
     * as it stood when it was asked for, and whole reads answer at once again.
     */
    holdWhole: () => {
      const waiting: (() => void)[] = [];
      world.whole = () => {
        const asked = world.card;
        return new Promise((resolve) => {
          waiting.push(() => resolve(wholeOf(asked)));
        });
      };
      return async () => {
        await waitFor(() => expect(waiting).toHaveLength(1));
        world.whole = () => wholeOf(world.card);
        await act(async () => {
          waiting[0]();
        });
      };
    },
  };
}

const THREAD_WORDS = "The words of the thread.";
const threaded = () =>
  boardCard({
    column: "todo",
    touched_seq: 1,
    comments: [
      {
        id: "hylla.work@main/comment/thread",
        author: "planner",
        body: THREAD_WORDS,
      },
    ],
  });

describe("a card whose thread is being read again", () => {
  it("keeps showing its outcome's words", async () => {
    const WORDS = "The words of the outcome.";
    const entry = { id: "hylla.work@main/outcome/thread", author: "planner" };
    const whole = boardCard({
      ...threaded(),
      outcomes: [{ ...entry, body: WORDS }],
    });
    // The light list as the desktop sends it: entries with no bodies.
    const light = {
      ...whole,
      thread_held: false,
      comments: whole.comments.map((c) => ({ ...c, body: "" })),
      outcomes: [{ ...entry, body: "" }],
    };
    const desk = readerDesk(whole);
    desk.world.read = light;
    await desk.read();
    await desk.holdOpen();
    const showCard = mountCard(desk.shown(), desk.d.client);
    await screen.findByText(WORDS);

    const moved = { touched_seq: 9, updated_seq: 9 };
    desk.world.card = { ...whole, ...moved };
    desk.world.read = { ...light, ...moved };
    desk.holdWhole();
    await desk.read();
    expect(desk.shown().thread_stale).toBe(true);
    showCard(desk.shown());
    expect(screen.getByTestId("kanban-thread-stale")).toBeTruthy();
    expect(screen.getByText(THREAD_WORDS)).toBeTruthy();
    expect(desk.shown().outcomes).toEqual([{ ...entry, body: WORDS }]);
    expect(await screen.findByText(WORDS)).toBeTruthy();
  });
});

describe("an editor opened through the real board reader", () => {
  it("sends each version in turn across a move, a held whole read and its late landing", async () => {
    const desk = readerDesk(threaded());
    await desk.read();
    await desk.holdOpen();
    const showCard = mountCard(desk.shown(), desk.d.client);

    await act(async () => {
      await pickCardAction("Move right to Done");
    });
    await statusSays("Moved to Done.");

    // Acknowledged, with no read yet: the board still says v1.
    expect(desk.shown().version).toBe("v1");
    let dialog = openText();
    typeIn(dialog, "Text", "Written after the move.");
    await press(dialog, "Save");
    await statusSays("Saved the title and text.");

    // The board read lands and the whole read does not: its fields are the
    // copy's, and only its thread is older.
    const land = desk.holdWhole();
    await desk.read();
    expect(desk.shown()).toMatchObject({
      version: "v3",
      column: "done",
      thread_stale: true,
    });
    showCard(desk.shown());
    expect(screen.getByTestId("kanban-thread-stale")).toBeTruthy();
    expect(screen.getByText(THREAD_WORDS)).toBeTruthy();
    dialog = openNames();
    toggleName(dialog, "planner");
    await press(dialog, "Save");
    await statusSays("Now goes to lead and planner.");

    // The whole read of v3 lands after v4 was acknowledged: v3 is one the
    // change passed through, so the change stays shown.
    await land();
    expect(desk.shown()).toMatchObject({ version: "v3" });
    expect(desk.shown().thread_stale).not.toBe(true);
    showCard(desk.shown());
    expect(screen.queryByTestId("kanban-thread-stale")).toBeNull();
    dialog = openNames();
    expect(isTicked(dialog, "planner")).toBe(true);
    await press(dialog, "Cancel");
    dialog = openText();
    expect(valueIn(dialog, "Text")).toBe("Written after the move.");
    typeIn(dialog, "Title", "Named after the late read");
    await press(dialog, "Save");
    expect(sent(desk.d)).toEqual([
      {
        card_id: desk.world.card.id,
        card_version: "v2",
        body: "Written after the move.",
      },
      {
        card_id: desk.world.card.id,
        card_version: "v3",
        to: ["lead", "planner"],
      },
      {
        card_id: desk.world.card.id,
        card_version: "v4",
        title: "Named after the late read",
      },
    ]);
    expect(desk.world.card).toMatchObject({
      version: "v5",
      title: "Named after the late read",
      body: "Written after the move.",
      to: ["lead", "planner"],
    });
  });

  // A comment moves the card's touched seq and leaves its version, which is
  // all a write is checked against.
  it("sends the same version when only the thread moved", async () => {
    const desk = readerDesk(threaded());
    await desk.read();
    await desk.holdOpen();
    const showCard = mountCard(desk.shown(), desk.d.client);
    desk.world.card = { ...desk.world.card, touched_seq: 9, updated_seq: 9 };
    desk.holdWhole();
    await desk.read();
    expect(desk.shown()).toMatchObject({ version: "v1", thread_stale: true });
    showCard(desk.shown());
    const dialog = openText();
    typeIn(dialog, "Text", "Written beside a new comment.");
    await press(dialog, "Save");
    await statusSays("Saved the title and text.");
    expect(sent(desk.d)).toEqual([
      {
        card_id: desk.world.card.id,
        card_version: "v1",
        body: "Written beside a new comment.",
      },
    ]);
  });

  it("keeps the acknowledged version over an older read that only moved the thread", async () => {
    const desk = readerDesk(threaded());
    await desk.read();
    await desk.holdOpen();
    const before = desk.shown();
    const showCard = mountCard(before, desk.d.client);
    await act(async () => {
      await pickCardAction("Move right to Done");
    });
    await statusSays("Moved to Done.");

    // Formed before the move: still v1 and To do, with a newer touched seq.
    desk.world.read = { ...threaded(), touched_seq: 9, updated_seq: 9 };
    desk.holdWhole();
    await desk.read();
    expect(desk.shown()).toMatchObject({
      version: "v1",
      column: "todo",
      thread_stale: true,
    });
    showCard(desk.shown());
    expect(screen.getByTestId("kanban-thread-stale")).toBeTruthy();
    expect(family()).toContain("In Done");
    const dialog = openNames();
    toggleName(dialog, "planner");
    await press(dialog, "Save");
    expect(sent(desk.d)).toEqual([
      {
        card_id: desk.world.card.id,
        card_version: "v2",
        to: ["lead", "planner"],
      },
    ]);
  });

  // The whole read is newer than the board's copy, so the card shows the copy
  // with no acknowledged change to lean on. The version sent is old and the
  // desktop refuses it. Nothing is written over, and the words stay.
  it("is refused, keeping the words, when the whole read is newer than the copy, and opens from the next read", async () => {
    const desk = readerDesk(threaded());
    await desk.read();
    desk.write({ title: "Saved elsewhere" });
    await desk.holdOpen();
    expect(desk.shown()).toMatchObject({
      version: "v1",
      title: threaded().title,
      thread_stale: true,
    });
    const showCard = mountCard(desk.shown(), desk.d.client);
    let dialog = openText();
    expect(valueIn(dialog, "Title")).toBe(threaded().title);
    typeIn(dialog, "Text", "Words kept through a refusal.");
    await press(dialog, "Save");
    expect(within(dialog).getByRole("alert").textContent).toContain(
      "changed on the other device",
    );
    expect(valueIn(dialog, "Text")).toBe("Words kept through a refusal.");
    expect(desk.world.card.body).toBe(threaded().body);

    await desk.read();
    await waitFor(() => expect(desk.shown().thread_stale).not.toBe(true));
    showCard(desk.shown());
    await press(dialog, "Cancel");
    dialog = openText();
    expect(valueIn(dialog, "Title")).toBe("Saved elsewhere");
    typeIn(dialog, "Text", "Words on the new version.");
    await press(dialog, "Save");
    expect(sent(desk.d).slice(-1)[0]).toEqual({
      card_id: desk.world.card.id,
      card_version: "v2",
      body: "Words on the new version.",
    });
    expect(desk.world.card).toMatchObject({
      title: "Saved elsewhere",
      body: "Words on the new version.",
    });
  });

  it("refuses a recipient change the same way, keeping the pick, and opens from the next read", async () => {
    const desk = readerDesk(threaded());
    await desk.read();
    desk.write({ to: ["planner"] });
    await desk.holdOpen();
    expect(desk.shown()).toMatchObject({ version: "v1", thread_stale: true });
    const showCard = mountCard(desk.shown(), desk.d.client);
    let dialog = openNames();
    expect(isTicked(dialog, "lead")).toBe(true);
    toggleName(dialog, "planner");
    await press(dialog, "Save");
    expect(within(dialog).getByRole("alert").textContent).toContain(
      "reload and try again",
    );
    expect(isTicked(dialog, "planner")).toBe(true);
    expect(desk.world.card.to).toEqual(["planner"]);

    await desk.read();
    await waitFor(() => expect(desk.shown().thread_stale).not.toBe(true));
    showCard(desk.shown());
    await press(dialog, "Cancel");
    dialog = openNames();
    expect(isTicked(dialog, "lead")).toBe(false);
    expect(isTicked(dialog, "planner")).toBe(true);
    toggleName(dialog, "lead");
    await press(dialog, "Save");
    expect(sent(desk.d).slice(-1)[0]).toEqual({
      card_id: desk.world.card.id,
      card_version: "v2",
      to: ["planner", "lead"],
    });
  });
});

/** A desktop that versions each change in turn, and refuses any other base. */
function chainDesk(id: string) {
  let at = 1;
  const next = (request: unknown) => {
    if ((request as { card_version: string }).card_version !== `v${at}`)
      throw STALE_WORDS;
    at += 1;
    return { card_id: id, column: "todo", version: `v${at}`, archived: false };
  };
  return desktop({
    hylla_card_edit: ({ request }) => next(request),
    hylla_card_reparent: ({ request }) => next(request),
    hylla_card_pin: ({ request }) => ({
      ...next(request),
      pinned: (request as { pinned: boolean }).pinned,
    }),
  });
}

describe("a late read under several acknowledged changes", () => {
  const parent = boardCard({
    id: "hylla.work@main/card/the-parent",
    title: "The parent",
    column: "todo",
  });
  const nested = (over: Partial<KanbanFreeCard> = {}) =>
    boardCard({ column: "todo", parent: parent.id, ...over });
  const pinnedCard = (over: Partial<KanbanFreeCard> = {}) =>
    boardCard({ column: "todo", pinned: true, ...over });
  const TAKE_OUT = "Take out from under “The parent”";

  it("keeps an edit and a detach over reads the changes passed through, and sends the last version", async () => {
    const first = nested();
    const d = chainDesk(first.id);
    const showCard = mountCard(first, d.client, [parent, first]);
    await act(async () => {
      await pickCardAction(TAKE_OUT);
    });
    await statusSays("Taken out from under “The parent”.");
    let dialog = openText();
    typeIn(dialog, "Title", "Accepted title");
    typeIn(dialog, "Text", "Accepted text");
    await press(dialog, "Save");
    await statusSays("Saved the title and text.");

    for (const late of [first, nested({ version: "v2", parent: undefined })]) {
      showCard(late);
      expect(headTitle()).toBe("Accepted title");
      expect(family()).not.toContain("under");
      expect(screen.getByText("Accepted text")).toBeTruthy();
    }
    dialog = openText();
    expect(valueIn(dialog, "Title")).toBe("Accepted title");
    expect(valueIn(dialog, "Text")).toBe("Accepted text");
    typeIn(dialog, "Text", "Written on after the late read");
    await press(dialog, "Save");
    expect(sent(d).slice(-1)[0]).toEqual({
      card_id: first.id,
      card_version: "v3",
      body: "Written on after the late read",
    });
  });

  it("keeps an edit made first through a later detach, over the read before both", async () => {
    const first = nested();
    const d = chainDesk(first.id);
    const showCard = mountCard(first, d.client, [parent, first]);
    let dialog = openText();
    typeIn(dialog, "Title", "Accepted title");
    await press(dialog, "Save");
    await statusSays("Saved the title and text.");
    await act(async () => {
      await pickCardAction(TAKE_OUT);
    });
    await statusSays("Taken out from under “The parent”.");

    showCard(first);
    expect(headTitle()).toBe("Accepted title");
    expect(family()).not.toContain("under");
    dialog = openText();
    expect(valueIn(dialog, "Title")).toBe("Accepted title");
    typeIn(dialog, "Text", "Written after the detach");
    await press(dialog, "Save");
    expect(sent(d).slice(-1)[0]).toEqual({
      card_id: first.id,
      card_version: "v3",
      body: "Written after the detach",
    });
  });

  it("keeps recipients and an unpin over a late read, and the next pin starts from them", async () => {
    const first = pinnedCard();
    const d = chainDesk(first.id);
    const showCard = mountCard(first, d.client);
    await act(async () => {
      await pickCardAction("Unpin");
    });
    await statusSays("Unpinned.");
    let dialog = openNames();
    toggleName(dialog, "planner");
    await press(dialog, "Save");
    await statusSays("Now goes to lead and planner.");

    showCard(pinnedCard({ version: "v2", pinned: false }));
    showCard(first);
    dialog = openNames();
    expect(isTicked(dialog, "lead")).toBe(true);
    expect(isTicked(dialog, "planner")).toBe(true);
    toggleName(dialog, "lead");
    await press(dialog, "Save");
    expect(sent(d).slice(-1)[0]).toEqual({
      card_id: first.id,
      card_version: "v3",
      to: ["planner"],
    });
    // The closed dialog hands focus back on a timer, and focus leaving an open
    // menu closes it: a menu opened before then loses its press.
    await statusSays("Now goes to planner.");

    // The edit's answer carries no pin, so the earlier unpin must still hold.
    await act(async () => {
      await pickCardAction("Pin to top");
    });
    await waitFor(() => expect(d.calls("hylla_card_pin")).toHaveLength(2));
    expect(d.calls("hylla_card_pin").slice(-1)[0]).toEqual({
      request: { card_id: first.id, card_version: "v4", pinned: true },
    });
  });

  it("drops every kept change when another writer's version arrives", async () => {
    const first = nested();
    const d = chainDesk(first.id);
    const showCard = mountCard(first, d.client, [parent, first]);
    await act(async () => {
      await pickCardAction(TAKE_OUT);
    });
    await statusSays("Taken out from under “The parent”.");
    let dialog = openText();
    typeIn(dialog, "Title", "Accepted title");
    await press(dialog, "Save");
    await statusSays("Saved the title and text.");

    const theirs = nested({ version: "theirs", title: "Their title" });
    showCard(theirs);
    expect(headTitle()).toBe("Their title");
    expect(family()).toContain("under “The parent”");
    dialog = openText();
    expect(valueIn(dialog, "Title")).toBe("Their title");
    typeIn(dialog, "Text", "On top of theirs");
    await press(dialog, "Save");
    // This desktop knows only its own chain and refuses the save; the subject
    // is the version the editor sent.
    expect(sent(d).slice(-1)[0]).toEqual({
      card_id: first.id,
      card_version: "theirs",
      body: "On top of theirs",
    });
  });
});
