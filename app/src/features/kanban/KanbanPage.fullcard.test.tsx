// @vitest-environment jsdom

import { goBoardHome } from "@/lib/boardHome";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import {
  requestQuestion,
  useOpenBoardOnLinkedQuestion,
} from "@/lib/questionLink";
import {
  askedCard,
  askForCard,
  forgetLinkedFiles,
} from "@/modules/editor/lib/linkedFiles";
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
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { desktop } from "./desktop.test-support";
import KanbanPage from "./KanbanPage";

/**
 * An open card takes the board's whole place under ONE bar: back, its title
 * on one line, and its actions named at the right (DL-583, DL-605, DL-607).
 * Nothing on it is open until the person opens it.
 */

// The page and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`). Installed before
// any module loads: some ask the desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => {
  stubDraftStorage();
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

const QA = "hylla.work@main/question/qa";

function freeCard(over: Partial<KanbanFreeCard>): KanbanFreeCard {
  return {
    id: "hylla.work@main/card/x",
    title: "x",
    column: "ready",
    branch: null,
    body: "",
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

const ALPHA = freeCard({
  id: "hylla.work@main/card/alpha",
  title: "Alpha card with a long title that runs past one line on a phone",
  body: "Alpha's own words.",
  comments: [
    { id: "c1", author: "builder", body: "First comment." },
    { id: "c2", author: "reviewer", body: "Second comment." },
  ],
  questions: [
    {
      id: "hylla.work@main/question/q0",
      author: "orchestrator",
      title: "Ship it?",
      body: "Ship it?",
      caused_by: null,
      answers: [{ id: "a0", author: "developer", body: "Yes." }],
    },
  ],
});

/** A card that is only a question, asked in the card's own words. */
const BETA = freeCard({
  id: "hylla.work@main/card/beta",
  title: "Beta asks one thing",
  created_seq: 2,
  topped_seq: 2,
  questions: [
    {
      id: QA,
      author: "orchestrator",
      title: null,
      body: "Beta asks one thing",
      caused_by: null,
      answers: [],
    },
  ],
});

function board(): KanbanBoard {
  return {
    columns: [
      { name: "ready", position: 0 },
      { name: "done", position: 1 },
    ],
    runs: [],
    cards: [],
    free_cards: [ALPHA, BETA],
    person: "developer",
    recipients_default: ["orchestrator"],
  };
}

function renderBoard(actions?: React.ReactNode) {
  const d = desktop({ hylla_kanban_board: () => board() });
  render(<KanbanPage client={d.client} actions={actions} />);
}

async function open(title: RegExp): Promise<HTMLElement> {
  fireEvent.click(await screen.findByRole("button", { name: title }));
  return screen.findByTestId("kanban-card-detail");
}

describe("an open card fills the board's place (DL-583, DL-605 item 1)", () => {
  it("draws no box, border or padding round it, and the page around it none", async () => {
    renderBoard();
    const card = await open(/^Open Alpha/);
    for (const cls of ["border", "rounded-lg", "max-w-3xl", "mx-auto"])
      expect(card.classList.contains(cls), cls).toBe(false);
    const page = card.closest<HTMLElement>("[data-board-page]");
    expect(page).not.toBeNull();
    expect(page?.className).not.toMatch(/(^|\s)(p|gap)-\d/);
  });

  it("shows no 'Back to board' and no words for the card's actions", async () => {
    renderBoard();
    await open(/^Open Alpha/);
    expect(document.body.textContent).not.toContain("Back to board");
    // The one ⋯ is named for a screen reader, and shows no word (DL-610).
    expect(document.body.textContent).not.toContain("Card actions");
    expect(
      screen.getAllByRole("button", { name: "Card actions" }),
    ).toHaveLength(1);
  });
});

describe("one bar over an open card (DL-607)", () => {
  it("is back, then the title on one line, then the card's one ⋯", async () => {
    renderBoard(<button type="button">Expand</button>);
    const card = await open(/^Open Alpha/);
    // No "Board" bar above the card.
    expect(screen.queryByRole("heading", { name: "Board" })).toBeNull();
    const bar = within(card).getByTestId("kanban-card-bar");
    const back = within(bar).getByRole("button", { name: "Back" });
    const title = within(bar).getByRole("heading", { level: 2 });
    expect(title.textContent).toBe(ALPHA.title);
    expect(
      back.compareDocumentPosition(title) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    // One ⋯ at the right, the bar's last control (DL-610 item 1).
    const more = within(bar).getByRole("button", { name: "Card actions" });
    expect(
      title.compareDocumentPosition(more) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    const controls = within(bar).getAllByRole("button");
    expect(controls[controls.length - 1]).toBe(more);
    // The view's own actions are on the same bar, ahead of the card's.
    const expand = within(bar).getByRole("button", { name: "Expand" });
    expect(
      expand.compareDocumentPosition(more) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    // No fold arrow on the bar.
    expect(bar.querySelector("[data-fold-arrow]")).toBeNull();
  });

  it("cuts the title to one line until it is pressed, which shows it whole", async () => {
    renderBoard();
    const card = await open(/^Open Alpha/);
    const toggle = within(card).getByTestId("kanban-card-head-toggle");
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    const heading = within(card).getByRole("heading", { level: 2 });
    expect(heading.className).toContain("truncate");
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(heading.className).not.toContain("truncate");
  });
});

describe("nothing is open when a card opens (DL-605 item 3)", () => {
  it("starts with the header and the comment box folded", async () => {
    renderBoard();
    const card = await open(/^Open Alpha/);
    expect(
      within(card)
        .getByTestId("kanban-card-head-toggle")
        .getAttribute("aria-expanded"),
    ).toBe("false");
    expect(
      within(card).getByTestId("composer-fold").getAttribute("aria-expanded"),
    ).toBe("false");
    const box = card.querySelector("[data-composer-body]");
    expect(box?.hasAttribute("hidden")).toBe(true);
  });

  it("starts a question card's reply box folded too", async () => {
    renderBoard();
    const card = await open(/^Open Beta/);
    expect(
      within(card).getByTestId("composer-fold").getAttribute("aria-expanded"),
    ).toBe("false");
  });

  // DL-610 item 4: on a phone the reply box starts closed ALWAYS, a tapped
  // push naming a question included; the question is still in view, marked.
  describe("on the phone build", () => {
    afterEach(() => {
      vi.unstubAllEnvs();
    });

    it("opens from the board with the reply box closed", async () => {
      vi.stubEnv("MODE", "mobile");
      renderBoard();
      const card = await open(/^Open Beta/);
      expect(
        within(card).getByTestId("composer-fold").getAttribute("aria-expanded"),
      ).toBe("false");
    });

    it("opens from a tapped push with the reply box closed, the question focused and marked", async () => {
      vi.stubEnv("MODE", "mobile");
      renderBoard();
      await screen.findByRole("button", { name: /^Open Beta/ });
      act(() => requestQuestion(QA));
      const card = await screen.findByTestId("kanban-card-detail");
      await waitFor(() =>
        expect(card.getAttribute("data-card-id")).toBe(BETA.id),
      );
      const question = card.querySelector<HTMLElement>(
        `[data-question-id="${QA}"]`,
      );
      expect(question).not.toBeNull();
      await waitFor(() => expect(document.activeElement).toBe(question));
      expect(question?.hasAttribute("data-question-linked")).toBe(true);
      expect(
        within(card).getByTestId("composer-fold").getAttribute("aria-expanded"),
      ).toBe("false");
      expect(
        card.querySelector("[data-composer-body]")?.hasAttribute("hidden"),
      ).toBe(true);
    });
  });

  it("opens a card left with its header and box open folded again, after another card or straight back", async () => {
    renderBoard();
    const folds = (card: HTMLElement) =>
      ["kanban-card-head-toggle", "composer-fold"].map((id) =>
        within(card).getByTestId(id).getAttribute("aria-expanded"),
      );
    let card = await open(/^Open Alpha/);
    fireEvent.click(within(card).getByTestId("composer-fold"));
    fireEvent.click(within(card).getByTestId("kanban-card-head-toggle"));
    expect(folds(card)).toEqual(["true", "true"]);
    fireEvent.click(within(card).getByRole("button", { name: "Back" }));
    card = await open(/^Open Beta/);
    fireEvent.click(within(card).getByRole("button", { name: "Back" }));
    card = await open(/^Open Alpha/);
    expect(folds(card), "after another card").toEqual(["false", "false"]);
    fireEvent.click(within(card).getByTestId("composer-fold"));
    fireEvent.click(within(card).getByRole("button", { name: "Back" }));
    card = await open(/^Open Alpha/);
    expect(folds(card), "straight back").toEqual(["false", "false"]);
  });
});

describe("Comments (n) counts comments alone", () => {
  it("leaves out the questions and their replies", async () => {
    renderBoard();
    const card = await open(/^Open Alpha/);
    within(card).getByRole("heading", { name: "Comments (2)" });
  });

  it("is not shown on a card holding only a question", async () => {
    renderBoard();
    const card = await open(/^Open Beta/);
    expect(within(card).queryByRole("heading", { name: /^Comments/ })).toBe(
      null,
    );
    expect(card.textContent).not.toContain("No comments");
    // The question is still there, once.
    expect(card.querySelectorAll("[data-question-id]").length).toBe(1);
  });
});

describe("focus after ‹ (Rule Zero: never left on the page's body)", () => {
  it("lands on the card back returns to, then on the card's tile on the board", async () => {
    renderBoard();
    await open(/^Open Alpha/);
    act(() => requestQuestion(QA));
    await waitFor(() =>
      expect(
        screen.getByTestId("kanban-card-detail").getAttribute("data-card-id"),
      ).toBe(BETA.id),
    );
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    const alpha = screen.getByTestId("kanban-card-detail");
    expect(alpha.getAttribute("data-card-id")).toBe(ALPHA.id);
    await waitFor(() => expect(document.activeElement).toBe(alpha));
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByRole("button", { name: /^Open Alpha/ }),
      ),
    );
  });
});

describe("back goes where the reader came from", () => {
  it("returns to the card open before a tapped push opened another", async () => {
    renderBoard();
    await open(/^Open Alpha/);
    act(() => requestQuestion(QA));
    await waitFor(() =>
      expect(
        screen.getByTestId("kanban-card-detail").getAttribute("data-card-id"),
      ).toBe(BETA.id),
    );
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(
      screen.getByTestId("kanban-card-detail").getAttribute("data-card-id"),
    ).toBe(ALPHA.id);
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(screen.queryByTestId("kanban-card-detail")).toBeNull();
    screen.getByRole("heading", { name: "Board" });
  });

  it("returns to the screen a push came from, after the cards it opened, even when one push followed another", async () => {
    const left = vi.fn();
    function Shell() {
      const [shown, setShown] = useState(false);
      useOpenBoardOnLinkedQuestion(
        () => setShown(true),
        shown,
        () => left,
        true,
      );
      return null;
    }
    const d = desktop({ hylla_kanban_board: () => board() });
    render(
      <>
        <Shell />
        <KanbanPage client={d.client} />
      </>,
    );
    await screen.findByRole("button", { name: /^Open Alpha/ });
    const shownId = () =>
      screen.getByTestId("kanban-card-detail").getAttribute("data-card-id");
    act(() => requestQuestion(QA));
    await waitFor(() => expect(shownId()).toBe(BETA.id));
    act(() => requestQuestion("hylla.work@main/question/q0"));
    await waitFor(() => expect(shownId()).toBe(ALPHA.id));
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(shownId()).toBe(BETA.id);
    expect(left).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(screen.queryByTestId("kanban-card-detail")).toBeNull();
    expect(left).toHaveBeenCalledTimes(1);
  });

  it("the board icon goes to the board's home: no card, at the top", async () => {
    renderBoard();
    await open(/^Open Alpha/);
    act(() => requestQuestion(QA));
    await waitFor(() =>
      expect(
        screen.getByTestId("kanban-card-detail").getAttribute("data-card-id"),
      ).toBe(BETA.id),
    );
    const page = document.querySelector<HTMLElement>("[data-board-page]");
    act(() => goBoardHome());
    expect(screen.queryByTestId("kanban-card-detail")).toBeNull();
    screen.getByRole("heading", { name: "Board" });
    // Home clears the way back: a later card's back goes to the board.
    await open(/^Open Alpha/);
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(screen.queryByTestId("kanban-card-detail")).toBeNull();
    expect(page?.isConnected).toBe(true);
  });
});

describe("the card under a file brought back by a relaunch (S9)", () => {
  afterEach(() => forgetLinkedFiles());

  it("opens the card a shown file asks for, so back from the file is that card", async () => {
    renderBoard();
    await screen.findByRole("button", { name: /^Open Beta asks one thing/ });
    act(() => askForCard(BETA.id));
    const card = await screen.findByTestId("kanban-card-detail");
    expect(card.getAttribute("data-card-id")).toBe(BETA.id);
    // Asked once: the board does not open it again after the person leaves.
    expect(askedCard()).toBeNull();
  });

  it("leaves a card the person has open as it is", async () => {
    renderBoard();
    await open(/^Open Alpha card/);
    act(() => askForCard(BETA.id));
    await waitFor(() => expect(askedCard()).toBeNull());
    expect(
      screen.getByTestId("kanban-card-detail").getAttribute("data-card-id"),
    ).toBe(ALPHA.id);
  });
});

describe("no debug footer", () => {
  it("never says how many events, runs or cards were read", async () => {
    renderBoard();
    await screen.findByRole("button", { name: /^Open Alpha/ });
    expect(screen.queryByTestId("kanban-footer")).toBeNull();
    expect(document.body.textContent).not.toMatch(/events: \d/);
  });
});
