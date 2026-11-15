// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { HyllaClient, KanbanFreeCard, KanbanQuestion } from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
import { clearMocks } from "@tauri-apps/api/mocks";
import { cleanup, render, screen, within } from "@testing-library/react";
import {
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  onTestFinished,
  vi,
} from "vitest";
import { desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

// The card and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`).
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => {
  stubDraftStorage();
  useWorkingFolder.getState().set("/work/hylla/app");
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  useWorkingFolder.getState().set(null);
});

function client(): HyllaClient {
  return desktop({
    hylla_attachment_place: () => ({
      project: "/work/hylla",
      in_repo: true,
      folder: "/work/hylla/.hylla/attachments",
      chosen: false,
      choose_in: "/work/hylla/.hylla/attachments",
    }),
  }).client;
}

const props = {
  person: "developer",
  recipientsDefault: ["lead"],
  onAnswered: vi.fn(),
  onClose: vi.fn(),
  onDeleted: vi.fn(),
  onArchived: vi.fn(),
  onMoved: vi.fn(),
};

function boardCard(over: Partial<KanbanFreeCard> = {}): KanbanFreeCard {
  return {
    id: "hylla.work@main/card/opening",
    title: "Open on what it holds",
    column: "waiting_on_human",
    branch: null,
    body: "The card's own words.",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
    ...over,
  };
}

const THREE = [
  { id: "c-1", author: "builder", body: "First words." },
  { id: "c-2", author: "reviewer", body: "Second words." },
  { id: "c-3", author: "builder", body: "Last words." },
];

/**
 * Whether `words` are out of sight under a fold: hidden, or, in a folded
 * comment, not yet drawn at all.
 */
function hidden(words: string): boolean {
  const drawn = screen.queryAllByText(words);
  if (drawn.length > 1) throw new Error(`"${words}" is drawn more than once`);
  return drawn.length === 0 || drawn[0].closest("[hidden]") !== null;
}

/** Records every element brought into view, by entry id or test id. */
function watchScrolls(): string[] {
  const seen: string[] = [];
  Element.prototype.scrollIntoView = function (this: Element) {
    seen.push(
      this.getAttribute("data-entry-id") ??
        this.getAttribute("data-testid") ??
        this.tagName,
    );
  };
  onTestFinished(() => {
    delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
  });
  return seen;
}

describe("an open card shows what it holds (DL-613)", () => {
  it("with comments, opens on the last comment, everything else folded", () => {
    const seen = watchScrolls();
    render(
      <KanbanCardDetail
        card={boardCard({
          comments: THREE,
          attachments: [
            {
              attachment_id: "f1",
              file_name: "notes.md",
              size: 7,
              sha256: "0".repeat(64),
              media_type: "text/markdown",
              author: "orchestrator",
            },
          ],
          outcomes: [{ id: "o-1", author: "builder", body: "Shipped." }],
        })}
        client={client()}
        {...props}
      />,
    );
    expect(hidden("Last words.")).toBe(false);
    expect(hidden("First words.")).toBe(true);
    expect(hidden("Second words.")).toBe(true);
    expect(hidden("The card's own words.")).toBe(true);
    expect(hidden("Shipped.")).toBe(true);
    expect(hidden("notes.md")).toBe(true);
    // Folded entries still say whose they are.
    expect(screen.getAllByText("builder")[0].closest("[hidden]")).toBeNull();
    expect(seen).toContain("c-3");
  });

  it("with only details, opens with Details open", () => {
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    expect(hidden("The card's own words.")).toBe(false);
    expect(
      screen
        .getByRole("button", { name: "Hide details" })
        .getAttribute("aria-expanded"),
    ).toBe("true");
  });

  it("never opens empty: with neither, what it holds opens", () => {
    render(
      <KanbanCardDetail
        card={boardCard({
          body: "",
          outcomes: [{ id: "o-1", author: "builder", body: "Shipped." }],
        })}
        client={client()}
        {...props}
      />,
    );
    expect(hidden("Shipped.")).toBe(false);
  });

  it("folds an answered question and keeps an open one showing", () => {
    const asked = (id: string, title: string, answered: boolean) =>
      ({
        id,
        author: "orchestrator",
        title,
        body: `Why ${title}`,
        caused_by: null,
        answers: answered
          ? [{ id: `${id}-a`, author: "developer", body: `Answer to ${title}` }]
          : [],
      }) satisfies KanbanQuestion;
    render(
      <KanbanCardDetail
        card={boardCard({
          questions: [
            asked("q-done", "Which colour?", true),
            asked("q-open", "Which size?", false),
          ],
        })}
        client={client()}
        {...props}
      />,
    );
    expect(hidden("Answer to Which colour?")).toBe(true);
    const done = screen.getByRole("listitem", { name: "Which colour?" });
    expect(
      within(done).getByRole("button", {
        name: "Show question by orchestrator",
      }),
    ).toBeTruthy();
    const open = screen.getByRole("listitem", { name: "Which size?" });
    expect(
      within(open)
        .getByRole("button", { name: "Hide question by orchestrator" })
        .getAttribute("aria-expanded"),
    ).toBe("true");
  });

  it("a second card opened in the same panel starts from its own default", () => {
    const { rerender } = render(
      <KanbanCardDetail
        card={boardCard({ comments: THREE })}
        client={client()}
        {...props}
      />,
    );
    expect(hidden("The card's own words.")).toBe(true);
    rerender(
      <KanbanCardDetail
        card={boardCard({
          id: "hylla.work@main/card/other",
          body: "Other card's words.",
        })}
        client={client()}
        {...props}
      />,
    );
    expect(hidden("Other card's words.")).toBe(false);
  });

  it("the first comment, arriving on a card opened with none, shows unfolded", () => {
    const card = boardCard();
    const { rerender } = render(
      <KanbanCardDetail card={card} client={client()} {...props} />,
    );
    rerender(
      <KanbanCardDetail
        card={{
          ...card,
          comments: [{ id: "c-1", author: "reviewer", body: "First words." }],
          outcomes: [{ id: "o-1", author: "builder", body: "Shipped." }],
        }}
        client={client()}
        {...props}
      />,
    );
    expect(hidden("First words.")).toBe(false);
    expect(hidden("Shipped.")).toBe(false);
  });

  it("a comment that arrives while the card is open shows unfolded", () => {
    const card = boardCard({ comments: THREE });
    const { rerender } = render(
      <KanbanCardDetail card={card} client={client()} {...props} />,
    );
    rerender(
      <KanbanCardDetail
        card={{
          ...card,
          comments: [
            ...THREE,
            { id: "c-4", author: "reviewer", body: "Newer words." },
          ],
        }}
        client={client()}
        {...props}
      />,
    );
    expect(hidden("Newer words.")).toBe(false);
    // The one it opened on stays as it was.
    expect(hidden("Last words.")).toBe(false);
  });

  it("a question that arrives while the comment box is empty takes the box, which stays open", () => {
    const card = boardCard();
    const { rerender } = render(
      <KanbanCardDetail card={card} client={client()} {...props} />,
    );
    openPinnedBox();
    const commentFold = within(
      screen.getByTestId("kanban-comment-form"),
    ).getByTestId("composer-fold");
    rerender(
      <KanbanCardDetail
        card={{
          ...card,
          questions: [
            {
              id: "q-1",
              author: "builder",
              title: "Ship it?",
              body: "Say yes or no.",
              caused_by: null,
              answers: [],
            },
          ],
        }}
        client={client()}
        {...props}
      />,
    );
    // The reply box is a box of its own: what was found in the comment box
    // is gone from the page, so a test that holds it must find it again.
    expect(screen.queryByTestId("kanban-comment-form")).toBeNull();
    expect(commentFold.isConnected).toBe(false);
    expect(
      within(screen.getByTestId("kanban-answer-form"))
        .getByTestId("composer-fold")
        .getAttribute("aria-expanded"),
    ).toBe("true");
  });
});
