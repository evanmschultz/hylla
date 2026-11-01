// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanCard, KanbanFreeCard } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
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
    const toggle = within(panel).getByRole("button", {
      name: step_key,
      exact: true,
    });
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
    const panel = screen.getByRole("region", { name: card.title, exact: true });
    fireEvent.click(
      within(panel).getByRole("button", { name: card.title, exact: true }),
    );
    expect(
      within(panel).getByRole("heading", {
        name: card.title,
        level: 2,
        exact: true,
      }),
    ).toBeTruthy();
    fireEvent.click(
      within(panel).getByRole("button", { name: "Edit title and text" }),
    );
    const dialog = screen.getByRole("dialog", { name: "Title and text" });
    fireEvent.change(within(dialog).getByLabelText("Title"), {
      target: { value: renamed },
    });
    await act(async () => {
      fireEvent.click(
        within(dialog).getByRole("button", { name: "Save", exact: true }),
      );
    });
    expect(d.calls("hylla_card_edit")).toEqual([
      {
        request: { card_id: card.id, card_version: "v1", title: renamed },
      },
    ]);
    expect(screen.queryByRole("dialog", { name: "Title and text" })).toBeNull();
    const renamedPanel = screen.getByRole("region", {
      name: renamed,
      exact: true,
    });
    expect(
      within(renamedPanel).getByRole("button", { name: renamed, exact: true }),
    ).toBeTruthy();
    expect(
      within(renamedPanel).getByRole("heading", {
        name: renamed,
        level: 2,
        exact: true,
      }),
    ).toBeTruthy();
    expect(
      screen.queryByRole("region", { name: card.title, exact: true }),
    ).toBeNull();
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
      exact: true,
    });
    expect(firstToggle.getAttribute("aria-expanded")).toBe(String(!hasComment));
    fireEvent.click(firstToggle);
    expect(firstToggle.getAttribute("aria-expanded")).toBe(String(hasComment));
    rerender(next);
    const details = screen.getByTestId("kanban-card-details");
    const toggle = within(details).getByRole("button", {
      name: hasComment ? "Show details" : "Hide details",
      exact: true,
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
    fireEvent.click(
      within(panel).getByRole("button", { name: card.title, exact: true }),
    );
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
    const question = within(panel).getByRole("listitem", {
      name: card.title,
      exact: true,
    });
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
        exact: true,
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
      exact: true,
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
