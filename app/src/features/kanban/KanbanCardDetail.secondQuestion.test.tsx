// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type {
  CardAnswerOutcome,
  KanbanFreeCard,
  KanbanQuestion,
} from "@/lib/hylla";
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
import { replyDesktop } from "./desktop.test-support";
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

/**
 * A card in Waiting on you raises its own question from its title and body.
 * An agent then asks the real question on the same card. Every open question
 * on a card is shown, can be read in full and can be answered, whatever came
 * before it and whatever it is called.
 */

const CARD = "hylla.work@main/card/pick-name";
const OTHER = "hylla.work@main/card/naming-rules";
const OTHER_Q = "hylla.work@main/question/rules";
const OTHER_ANSWER = "hylla.work@main/answer/rules-yes";
const OWN_Q =
  "hylla.work@main/question/card-0190aaaa-bbbb-7ccc-8ddd-eeeeffff0000";
const SECOND_Q = "hylla.work@main/question/real-ask";
const TITLE = "Pick the release name";
const POINTER = "Short pointer. The question is asked below.";
const LAST_LINE = "Reply with the one name you want.";

const outcome: CardAnswerOutcome = {
  answer_id: "hylla.work@main/answer/sent",
  run_id: null,
  step_key: null,
  run_status: null,
};

interface Factors {
  sameTitle: boolean;
  crossCardAnswerLink: boolean;
  longBody: boolean;
  firstAnswered: boolean;
}

const OBSERVED: Factors = {
  sameTitle: true,
  crossCardAnswerLink: true,
  longBody: true,
  firstAnswered: true,
};

function secondBody(f: Factors): string {
  const links = f.crossCardAnswerLink
    ? "See [the rules card](./ref/l1) and [your earlier answer](./ref/l2)."
    : "See [the rules card](./ref/l1).";
  const filler = f.longBody
    ? Array.from(
        { length: 40 },
        (_, i) =>
          `Point ${i + 1}: the name must read well in the title bar, the dock and the store page.`,
      ).join("\n\n")
    : "One short point.";
  return `${links}\n\n${filler}\n\n${LAST_LINE}`;
}

function shownCard(f: Factors): KanbanFreeCard {
  const own: KanbanQuestion = {
    id: OWN_Q,
    author: "orchestrator",
    title: TITLE,
    body: POINTER,
    caused_by: null,
    answers: f.firstAnswered
      ? [
          {
            id: "hylla.work@main/answer/pointer-read",
            author: "developer",
            body: "Read it.",
          },
        ]
      : [],
  };
  const second: KanbanQuestion = {
    id: SECOND_Q,
    author: "orchestrator",
    title: f.sameTitle ? TITLE : "Which name ships?",
    body: secondBody(f),
    caused_by: null,
    answers: [],
    links: [
      { key: "l1", target: { kind: "card", id: OTHER, title: "Naming rules" } },
      ...(f.crossCardAnswerLink
        ? [
            {
              key: "l2",
              target: {
                kind: "comment" as const,
                id: OTHER_ANSWER,
                entry: "answer" as const,
                card_id: OTHER,
              },
            },
          ]
        : []),
    ],
  };
  return {
    id: CARD,
    title: TITLE,
    column: "waiting_on_human",
    branch: null,
    body: POINTER,
    version: "v-pick",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 2,
    comments: [],
    questions: [own, second],
    outcomes: [],
  };
}

function otherCard(): KanbanFreeCard {
  return {
    id: OTHER,
    title: "Naming rules",
    column: "done",
    branch: null,
    body: "How names are picked.",
    version: "v-rules",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [
      {
        id: OTHER_Q,
        author: "orchestrator",
        title: "Keep names short?",
        body: "",
        caused_by: null,
        answers: [{ id: OTHER_ANSWER, author: "developer", body: "Yes." }],
      },
    ],
    outcomes: [],
  };
}

function show(f: Factors, edit: (card: KanbanFreeCard) => void = () => {}) {
  const answer = vi.fn().mockResolvedValue(outcome);
  const card = shownCard(f);
  edit(card);
  render(
    <KanbanCardDetail
      card={card}
      boardCards={[card, otherCard()]}
      person="developer"
      recipientsDefault={["lead"]}
      client={replyDesktop(answer).client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
  return { answer };
}

/** The second question's list item, as the page draws it. */
function secondItem(): HTMLElement {
  const list = screen.getByTestId("kanban-questions");
  const item = list.querySelector<HTMLElement>(
    `[data-question-id="${SECOND_Q}"]`,
  );
  if (item === null) throw new Error("the second question is not drawn");
  return item;
}

const isHidden = (el: Element) => el.closest("[hidden]") !== null;

const CASES: [string, Factors][] = [
  [
    "as observed: same title, cross-card answer link, long, first answered",
    OBSERVED,
  ],
  ["with a title of its own", { ...OBSERVED, sameTitle: false }],
  [
    "with no link to an answer on another card",
    { ...OBSERVED, crossCardAnswerLink: false },
  ],
  ["with a short body", { ...OBSERVED, longBody: false }],
  [
    "while the card's own question is still open",
    { ...OBSERVED, firstAnswered: false },
  ],
];

describe("a second open question on a card that raised its own", () => {
  it.each(CASES)("is drawn, open and not hidden: %s", (_, f) => {
    show(f);
    const item = secondItem();
    expect(item.getAttribute("data-question-open")).toBe("true");
    expect(isHidden(item)).toBe(false);
    expect(item.textContent).toContain("Question · Open");
  });

  it.each(CASES)("can be read to its last line: %s", (_, f) => {
    show(f);
    const item = secondItem();
    const last = within(item).getByText(LAST_LINE, { exact: false });
    if (isHidden(last)) {
      fireEvent.click(
        within(item).getByRole("button", { name: /^Show full question/ }),
      );
    }
    expect(isHidden(last)).toBe(false);
  });

  it.each(CASES)("can be answered: %s", async (_, f) => {
    const { answer } = show(f);
    const item = secondItem();
    const reply = within(item).queryByRole("button", { name: "Reply" });
    if (reply !== null) fireEvent.click(reply);
    openPinnedBox();
    fireEvent.change(screen.getByLabelText(/^Your reply to:/), {
      target: { value: "Fjord" },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send reply" }));
    });
    expect(answer).toHaveBeenCalledTimes(1);
    expect(answer.mock.calls[0]?.[1]).toBe(SECOND_Q);
  });

  // What tells it apart from the card's own question: a line of its own
  // words, not only the card's title drawn once above both.
  it.each(CASES)("leads with a heading of its own: %s", (_, f) => {
    show(f);
    const item = secondItem();
    expect(within(item).queryByRole("heading")).not.toBeNull();
  });

  it("with the card's title, is drawn as any question: its heading, its outline, its words on request", () => {
    show(OBSERVED);
    const item = secondItem();
    const heading = within(item).getByRole("heading", { name: TITLE });
    expect(item.getAttribute("aria-labelledby")).toBe(heading.id);
    expect(item.className).toMatch(/\bborder\b/);
    const arrow = within(item).getByRole("button", {
      name: `Show full question ${TITLE}`,
    });
    const last = within(item).getByText(LAST_LINE, { exact: false });
    fireEvent.click(arrow);
    expect(isHidden(last)).toBe(false);
  });

  it("is what the box answers once the card's own question is answered", () => {
    show(OBSERVED);
    openPinnedBox();
    const item = secondItem();
    const heading = within(item).getByRole("heading", { name: TITLE });
    expect(isHidden(heading)).toBe(false);
    expect(within(item).getByTestId("kanban-replying-here")).toBeTruthy();
    const box = screen.getByLabelText(/^Your reply to:/);
    expect(box.getAttribute("aria-labelledby")?.split(" ")).toContain(
      heading.id,
    );
  });
});

/** The card's own question, as the page draws it. */
function ownItem(): HTMLElement {
  const item = screen
    .getByTestId("kanban-questions")
    .querySelector<HTMLElement>(`[data-question-id="${OWN_Q}"]`);
  if (item === null) throw new Error("the card's own question is not drawn");
  return item;
}

// Its words are the card's title and body, already in the header and its
// Details: it is drawn once, there.
describe("the question a card raises from its own words", () => {
  it("draws no heading, outline or second copy of its words", () => {
    show({ ...OBSERVED, firstAnswered: false });
    const item = ownItem();
    expect(within(item).queryByRole("heading")).toBeNull();
    expect(item.className).not.toMatch(/\bborder\b/);
    expect(within(item).queryByText("Full question")).toBeNull();
    expect(within(item).queryByTestId("kanban-replying-here")).toBeNull();
    expect(screen.getAllByRole("listitem", { name: TITLE })).toContain(item);
  });

  it("keeps words that differ from the card's folded behind Full question", () => {
    const WORDS = "The words the card had when it was asked.";
    show({ ...OBSERVED, firstAnswered: false }, (card) => {
      card.questions[0].body = WORDS;
    });
    const item = ownItem();
    expect(within(item).queryByRole("heading")).toBeNull();
    expect(isHidden(within(item).getByText(WORDS))).toBe(true);
    expect(
      within(item).getByRole("button", { name: `Show full question ${TITLE}` }),
    ).toBeTruthy();
  });
});
