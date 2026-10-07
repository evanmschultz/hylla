// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { HyllaClient, KanbanFreeCard } from "@/lib/hylla";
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
import { KanbanCardDetail } from "./KanbanCardDetail";

/**
 * Who what the reader writes on a card goes to (DL-554): the default
 * recipients unless they pick otherwise, and Respond and Respond all, which
 * address exactly whom they say (DL-555 item 3). Then how far each item has
 * got with each recipient (DL-439 item 7).
 */

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const CARD = "hylla.work@main/card/send";
const ME = "developer";
const DEFAULT_TO = ["lead"];
const AT = "2026-10-07T12:00:00Z";

function boardCard(over: Partial<KanbanFreeCard> = {}): KanbanFreeCard {
  return {
    id: CARD,
    title: "Ship the board",
    column: "todo",
    branch: null,
    body: "",
    version: "v1",
    author: "lead",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 3,
    comments: [
      { id: "c-builder", author: "builder", body: "Built it." },
      { id: "c-mine", author: ME, body: "Thanks." },
      { id: "c-planner", author: "planner", body: "Planned it." },
    ],
    questions: [],
    outcomes: [],
    writers: ["lead", "builder", ME, "planner"],
    ...over,
  };
}

function client() {
  return {
    kanbanCardComment: vi.fn(async () => ({
      node_id: "hylla.work@main/comment/new",
      card_id: CARD,
      attached: 0,
    })),
    kanbanCardAnswer: vi.fn(async () => ({
      answer_id: "hylla.work@main/answer/new",
      run_id: null,
      step_key: null,
      run_status: null,
    })),
    kanbanCardDelete: vi.fn(),
  } as unknown as HyllaClient & {
    kanbanCardComment: ReturnType<typeof vi.fn>;
    kanbanCardAnswer: ReturnType<typeof vi.fn>;
  };
}

function panel(card: KanbanFreeCard, c = client()) {
  render(
    <KanbanCardDetail
      card={card}
      person={ME}
      recipientsDefault={DEFAULT_TO}
      client={c}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
  return c;
}

const entry = (id: string) =>
  document.querySelector<HTMLElement>(`[data-entry-id="${id}"]`) as HTMLElement;

/** The names on the comment box's chips, in order. */
function chips(): string[] {
  const to = within(screen.getByTestId("kanban-comment-form")).getByRole(
    "group",
    { name: "To" },
  );
  return [...to.querySelectorAll("[data-recipient]")].map(
    (c) => c.getAttribute("data-recipient") ?? "",
  );
}

async function sendComment(text: string): Promise<void> {
  const form = screen.getByTestId("kanban-comment-form");
  fireEvent.change(within(form).getByRole("textbox"), {
    target: { value: text },
  });
  await act(async () => {
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
  });
}

describe("the comment box's recipients", () => {
  it("start as the default recipients, and a send goes to exactly them", async () => {
    const c = panel(boardCard());
    expect(chips()).toEqual(DEFAULT_TO);
    await sendComment("Looks right.");
    expect(c.kanbanCardComment).toHaveBeenCalledWith(
      CARD,
      expect.any(String),
      "Looks right.",
      DEFAULT_TO,
      [],
    );
  });

  it("offer the default recipients and the card's writers, never the reader", async () => {
    panel(boardCard());
    fireEvent.keyDown(screen.getByRole("button", { name: "Add recipient" }), {
      key: "Enter",
    });
    const menu = await screen.findByRole("menu");
    expect(
      within(menu)
        .getAllByRole("menuitemcheckbox")
        .map((o) => o.textContent),
    ).toEqual(["lead", "builder", "planner"]);
  });
});

describe("Respond and Respond all (DL-554 item 3, DL-555 item 3)", () => {
  it("sit in the first line of each comment someone else wrote, and not on the reader's own", () => {
    panel(boardCard());
    const builder = entry("c-builder");
    const head = builder.querySelector("[data-entry-head]") as HTMLElement;
    expect(
      within(head).getByRole("button", { name: "Respond to builder" }),
    ).toBeTruthy();
    expect(
      within(head).getByRole("button", {
        name: "Respond all: lead, builder, planner",
      }),
    ).toBeTruthy();
    expect(
      within(entry("c-mine")).queryByRole("button", { name: /^Respond/ }),
    ).toBeNull();
  });

  it("Respond addresses that comment's author and nobody else, and puts focus in the box", async () => {
    const c = panel(boardCard());
    fireEvent.click(screen.getByRole("button", { name: "Respond to planner" }));
    expect(chips()).toEqual(["planner"]);
    expect(document.activeElement).toBe(
      within(screen.getByTestId("kanban-comment-form")).getByRole("textbox"),
    );
    await sendComment("Agreed.");
    expect(c.kanbanCardComment).toHaveBeenCalledWith(
      CARD,
      expect.any(String),
      "Agreed.",
      ["planner"],
      [],
    );
    // Sent: the next comment starts from the default again.
    expect(chips()).toEqual(DEFAULT_TO);
  });

  it("Respond all addresses every writer but the reader, with no default added", async () => {
    const c = panel(boardCard({ writers: ["builder", ME, "planner"] }));
    fireEvent.click(
      within(entry("c-builder")).getByRole("button", {
        name: "Respond all: builder, planner",
      }),
    );
    expect(chips()).toEqual(["builder", "planner"]);
    await sendComment("Both of you.");
    expect(c.kanbanCardComment).toHaveBeenCalledWith(
      CARD,
      expect.any(String),
      "Both of you.",
      ["builder", "planner"],
      [],
    );
  });

  it("Respond all is not offered when nobody else has written", () => {
    panel(
      boardCard({
        author: "builder",
        comments: [{ id: "c-builder", author: "builder", body: "Built it." }],
        writers: ["builder", ME],
      }),
    );
    expect(
      screen.getByRole("button", { name: "Respond to builder" }),
    ).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Respond all/ })).toBeNull();
  });

  it("on a reply, moves the box off the question it was replying to", () => {
    panel(
      boardCard({
        comments: [],
        questions: [
          {
            id: "q-open",
            author: "lead",
            title: "Ready?",
            body: "",
            caused_by: null,
            answers: [],
          },
          {
            id: "q-done",
            author: ME,
            title: "Which build?",
            body: "",
            caused_by: null,
            answers: [
              { id: "a-builder", author: "builder", body: "The last." },
            ],
          },
        ],
      }),
    );
    // A card opens replying to its open question; a question keeps Reply.
    expect(screen.getByTestId("kanban-answer-form")).toBeTruthy();
    expect(
      within(
        document.querySelector('[data-question-id="q-open"]') as HTMLElement,
      ).queryByRole("button", { name: /^Respond/ }),
    ).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Respond to builder" }));
    expect(screen.queryByTestId("kanban-answer-form")).toBeNull();
    expect(chips()).toEqual(["builder"]);
  });
});

describe("a reply's recipients", () => {
  it("start as whoever asked and the default recipients, and the send says so", async () => {
    const c = panel(
      boardCard({
        comments: [],
        questions: [
          {
            id: "q-open",
            author: "builder",
            title: "Ready?",
            body: "",
            caused_by: null,
            answers: [],
          },
        ],
      }),
    );
    const form = screen.getByTestId("kanban-answer-form");
    expect(
      [
        ...within(form)
          .getByRole("group", { name: "To" })
          .querySelectorAll("[data-recipient]"),
      ].map((x) => x.getAttribute("data-recipient")),
    ).toEqual(["builder", ...DEFAULT_TO]);
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Yes." },
    });
    await act(async () => {
      fireEvent.click(within(form).getByRole("button", { name: "Send reply" }));
    });
    expect(c.kanbanCardAnswer).toHaveBeenCalledWith(CARD, "q-open", "Yes.", [
      "builder",
      ...DEFAULT_TO,
    ]);
  });
});

describe("how far each item has got (DL-439 item 7)", () => {
  const sent = boardCard({
    comments: [
      {
        id: "c-mine",
        author: ME,
        body: "Please look.",
        to: ["lead", "builder", "planner"],
        sent_at: AT,
        receipts: [
          { to: "lead", stage: "delivered", at: AT },
          { to: "lead", stage: "received", at: "2026-10-07T12:00:05Z" },
          { to: "builder", stage: "delivered", at: AT },
        ],
      },
      { id: "c-old", author: ME, body: "From before.", to: [] },
    ],
    to: ["lead"],
    sent_at: null,
    receipts: [],
  });

  it("says each state in words, one line each, under the item", () => {
    panel(sent);
    const lines = [
      ...entry("c-mine").querySelectorAll("[data-delivery-state]"),
    ].map((l) => [l.getAttribute("data-delivery-state"), l.textContent]);
    expect(lines).toEqual([
      ["received", "To lead · Received"],
      ["delivered", "To builder · Delivered, not yet received"],
      ["pending", "To planner · Not delivered yet"],
    ]);
    // Each with its own icon beside the words, never colour alone.
    for (const l of entry("c-mine").querySelectorAll("[data-delivery-state]"))
      expect(l.querySelector("svg[aria-hidden='true']")).not.toBeNull();
    // Sent to no one: never sent, so nothing is said.
    expect(entry("c-old").querySelector("[data-testid='delivery']")).toBeNull();
  });

  it("shows the times only when the line is opened, with the one fold arrow", () => {
    panel(sent);
    const delivery = entry("c-mine").querySelector(
      "[data-testid='delivery']",
    ) as HTMLElement;
    const body = delivery.querySelector("[data-fold-body]") as HTMLElement;
    expect(body.hidden).toBe(true);
    const arrow = within(delivery).getByRole("button", {
      name: /^Show delivery times/,
    });
    fireEvent.click(arrow);
    expect(body.hidden).toBe(false);
    const times = [...body.querySelectorAll("time")].map((t) =>
      t.getAttribute("datetime"),
    );
    expect(times).toEqual([AT, AT, "2026-10-07T12:00:05Z", AT]);
    expect(body.textContent).toContain("planner: not delivered yet");
  });

  it("says so where the time a card was sent was not kept", () => {
    panel(sent);
    const card = screen
      .getAllByTestId("delivery")
      .find((d) => d.closest("[data-entry-id]") === null) as HTMLElement;
    expect(card.textContent).toContain("To lead · Not delivered yet");
    expect(card.textContent).toContain("time not kept");
  });
});

describe("the reader's own reply, before the board holds it", () => {
  it("is named as the board names the reader, never a word of the screen's own", async () => {
    panel(
      boardCard({
        comments: [],
        questions: [
          {
            id: "q-open",
            author: "builder",
            title: "Ready?",
            body: "",
            caused_by: null,
            answers: [],
          },
        ],
      }),
    );
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Yes." },
    });
    await act(async () => {
      fireEvent.click(within(form).getByRole("button", { name: "Send reply" }));
    });
    const replies = await waitFor(() =>
      screen.getByRole("list", { name: "Replies" }),
    );
    expect(
      (replies.querySelector("[data-entry-by]") as HTMLElement).textContent,
    ).toBe(ME);
  });
});
