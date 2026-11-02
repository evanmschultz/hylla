// @vitest-environment jsdom

import { TEST_BOARD_SYNC } from "@/lib/boardSync.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import { pendingQuestion, settleQuestion } from "@/lib/questionLink";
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
import { desktop, type TestDesktop } from "./desktop.test-support";
import KanbanPage from "./KanbanPage";
import { openPinnedBox } from "./pinnedBox.test-support";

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

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  const left = pendingQuestion();
  if (left !== null) settleQuestion(left);
});

/**
 * A link in a card's text (DL-650) opens what its item's `links` say, the way
 * a tapped push does: a card or a comment by the board's one linked jump, a
 * file the way the card's own file list opens it. Every piece of text that
 * carries links draws them: the card's body, a comment, a question, a reply,
 * an outcome. A draft not sent yet has no links, so it draws only words.
 */

const HERE = "hylla.work@main/card/here";
const THERE = "hylla.work@main/card/there";
const THERE_COMMENT = "hylla.work@main/comment/there-1";
const FILE_ID = "hylla.work@main/attachment/plan";
/** An item of `kind` the board does not show: archived, or on a card that is. */
const GONE = (kind: string) => `hylla.work@main/${kind}/gone`;
const ASKS = "hylla.work@main/card/asks";
/** Longer than one of the test desktop's polls, so the next read has landed. */
const NEXT_READ = { timeout: TEST_BOARD_SYNC.mark_poll_ms * 3 };

function card(over: Partial<KanbanFreeCard>): KanbanFreeCard {
  return {
    id: HERE,
    title: "Here",
    column: "backlog",
    branch: null,
    body: "",
    version: "v1",
    author: "lead",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
    writers: ["lead", "developer"],
    ...over,
  };
}

function board(): KanbanBoard {
  return {
    columns: [{ name: "backlog", position: 0 }],
    runs: [],
    cards: [],
    free_cards: [
      card({
        body: "Read [the plan](./ref/f1) and [the other card](./ref/c1).",
        attachments: [
          {
            attachment_id: FILE_ID,
            file_name: "plan.md",
            size: 2048,
            sha256: "0".repeat(64),
            media_type: "text/markdown",
            author: "lead",
          },
        ],
        links: [
          {
            key: "f1",
            target: { kind: "file", attachment_id: FILE_ID },
          },
          { key: "c1", target: { kind: "card", id: THERE } },
        ],
        comments: [
          {
            id: "hylla.work@main/comment/here-1",
            kind: "comment",
            author: "lead",
            body: "As [their reply](./ref/r1) says.",
            links: [
              { key: "r1", target: { kind: "comment", id: THERE_COMMENT } },
            ],
          },
        ],
        questions: [
          {
            id: "hylla.work@main/question/here-q",
            author: "lead",
            title: "Same as [that one](./ref/q1)?",
            body: "",
            caused_by: null,
            answers: [
              {
                id: "hylla.work@main/answer/here-a",
                kind: "answer",
                author: "developer",
                body: "See [the reply](./ref/a1).",
                links: [
                  { key: "a1", target: { kind: "comment", id: THERE_COMMENT } },
                ],
              },
            ],
            links: [
              { key: "q1", target: { kind: "comment", id: THERE_COMMENT } },
            ],
          },
        ],
        outcomes: [
          {
            id: "hylla.work@main/outcome/here-o",
            kind: "outcome",
            author: "lead",
            body: "Done, as [agreed](./ref/o1).",
            links: [
              { key: "o1", target: { kind: "comment", id: THERE_COMMENT } },
            ],
          },
        ],
      }),
      card({
        id: THERE,
        title: "There",
        // A pick reads its card first, so a card archived since is never linked.
        archived: false,
        comments: [
          {
            id: THERE_COMMENT,
            kind: "comment",
            author: "lead",
            body: "The answer is here.",
          },
        ],
      }),
      card({
        id: ASKS,
        title: "Asks",
        comments: [
          {
            id: "hylla.work@main/comment/asks-1",
            kind: "comment",
            author: "lead",
            body: "Was [gone card](./ref/g1), [gone comment](./ref/g2), [gone question](./ref/g3), [gone reply](./ref/g4) and [gone outcome](./ref/g5).",
            links: [
              { key: "g1", target: { kind: "card", id: GONE("card") } },
              {
                key: "g2",
                target: {
                  kind: "comment",
                  id: GONE("comment"),
                  entry: "comment",
                },
              },
              {
                key: "g3",
                target: {
                  kind: "comment",
                  id: GONE("question"),
                  entry: "question",
                },
              },
              {
                key: "g4",
                target: {
                  kind: "comment",
                  id: GONE("answer"),
                  entry: "answer",
                },
              },
              {
                key: "g5",
                target: {
                  kind: "comment",
                  id: GONE("outcome"),
                  entry: "outcome",
                },
              },
            ],
          },
        ],
        questions: [
          {
            id: "hylla.work@main/question/asks-q",
            author: "lead",
            title: "Same as [that one](./ref/q1)?",
            body: "",
            caused_by: null,
            answers: [],
            links: [
              { key: "q1", target: { kind: "comment", id: THERE_COMMENT } },
            ],
          },
          {
            id: "hylla.work@main/question/asks-q2",
            author: "lead",
            title: "Still the same?",
            body: "",
            caused_by: "hylla.work@main/question/asks-q",
            answers: [],
          },
        ],
      }),
    ],
    person: "developer",
    recipients_default: ["lead"],
  };
}

/** Says somebody else wrote on the board `openCard` opened, moving its mark. */
let wrote: () => void = () => {};

/** What the page sent the desktop `openCard` opened, by command. */
let sent: TestDesktop["calls"] = () => [];

async function openCard(title: string, read: () => KanbanBoard = board) {
  const d = desktop({
    hylla_kanban_board: () => read(),
    hylla_link_candidates: () => ({
      mode: "card",
      items: [{ kind: "card", id: THERE, title: "There", column: "backlog" }],
      start: 0,
      total: 1,
    }),
    hylla_card_comment: () => ({
      node_id: "hylla.work@main/comment/sent",
      card_id: HERE,
      attached: 0,
    }),
  });
  const { client } = d;
  wrote = d.wrote;
  sent = d.calls;
  render(<KanbanPage client={client} />);
  fireEvent.click(
    await screen.findByRole("button", { name: new RegExp(`^Open ${title}`) }),
  );
  return screen.findByRole("region", { name: title });
}

const openHere = () => openCard("Here");
const openAsks = () => openCard("Asks");

/** Unfolds every fold on the open card, so each piece of text shows. */
function unfoldAll(panel: HTMLElement): void {
  for (const b of within(panel).queryAllByRole("button", { name: /^Show / })) {
    if (b.getAttribute("aria-expanded") === "false") fireEvent.click(b);
  }
}

/** The comment form's text, as the card will show it. */
function draftPreview(form: HTMLElement): HTMLElement {
  const choice = within(form).getByRole("group", {
    name: "Show your comment as",
  });
  act(() => {
    fireEvent.click(within(choice).getByRole("button", { name: "Rendered" }));
  });
  return screen.getByRole("region", { name: "Preview of your comment" });
}

describe("a link in card text", () => {
  it("to a comment on another card opens that card on that comment", async () => {
    const here = await openHere();
    fireEvent.click(within(here).getByRole("link", { name: "their reply" }));
    await screen.findByRole("region", { name: "There" });
    await waitFor(() =>
      expect(
        (document.activeElement as HTMLElement | null)?.dataset.entryId,
      ).toBe(THERE_COMMENT),
    );
    expect(pendingQuestion()).toBeNull();
  });

  it("to a card opens that card", async () => {
    const here = await openHere();
    unfoldAll(here);
    fireEvent.click(within(here).getByRole("link", { name: "the other card" }));
    await screen.findByRole("region", { name: "There" });
    expect(pendingQuestion()).toBeNull();
  });

  it("is drawn in a question, its reply and an outcome, each from its own links", async () => {
    const here = await openHere();
    unfoldAll(here);
    for (const name of ["that one", "the reply", "agreed"]) {
      expect(within(here).getByRole("link", { name })).toBeTruthy();
    }
  });

  it("to a file opens its linked version full size, never the file list's open of today's file", async () => {
    const here = await openHere();
    unfoldAll(here);
    fireEvent.click(within(here).getByRole("link", { name: "the plan" }));
    const view = await screen.findByTestId("link-full-view");
    expect(view.getAttribute("data-attachment-id")).toBe(FILE_ID);
    expect(screen.queryByTestId("card-file-open")).toBeNull();
  });

  it.each([
    ["gone card", "That card isn't on the board."],
    ["gone comment", "That comment isn't on the board."],
    ["gone question", "That question isn't on the board."],
    ["gone reply", "That reply isn't on the board."],
    ["gone outcome", "That outcome isn't on the board."],
  ])("to %s says what it is that is not on the board", async (name, said) => {
    const asks = await openAsks();
    unfoldAll(asks);
    fireEvent.click(within(asks).getByRole("link", { name }));
    const notice = await screen.findByTestId("kanban-link-missed");
    expect(notice.textContent).toContain(said);
  });

  it("names its item by the link's label, never its address", async () => {
    const here = await openAsks();
    unfoldAll(here);
    expect(
      within(here).getByRole("button", {
        name: "Details of question by lead: Same as that one?",
      }),
    ).toBeTruthy();
    // A follow-up names its original the same way.
    expect(
      within(here).getByRole("link", { name: "Same as that one?" }),
    ).toBeTruthy();
    const names = [...here.querySelectorAll("[aria-label]")].map((el) =>
      el.getAttribute("aria-label"),
    );
    expect(names.filter((n) => n?.includes("./ref/"))).toEqual([]);
  });

  it("not on the board is drawn in the row as plain words, with nothing to press", async () => {
    const here = await openAsks();
    unfoldAll(here);
    const row = within(here)
      .getAllByRole("list", { name: "Links in this comment" })
      .find((l) => l.textContent?.includes("not on the board"));
    if (row === undefined) throw new Error("no row lists the gone links");
    expect(
      within(row)
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual([
      "A card not on the board",
      "A comment not on the board",
      "A question not on the board",
      "A reply not on the board",
      "An outcome not on the board",
    ]);
    expect(
      row.querySelectorAll("a, button, [role=link], [tabindex]"),
    ).toHaveLength(0);
  });

  it("to a card that comes back to the board drops its notice", async () => {
    let shown = board();
    const asks = await openCard("Asks", () => shown);
    unfoldAll(asks);
    fireEvent.click(within(asks).getByRole("link", { name: "gone card" }));
    await screen.findByTestId("kanban-link-missed");
    shown = {
      ...shown,
      free_cards: [
        ...shown.free_cards,
        card({ id: GONE("card"), title: "Back again" }),
      ],
    };
    wrote();
    await waitFor(
      () => expect(screen.queryByTestId("kanban-link-missed")).toBeNull(),
      NEXT_READ,
    );
  });

  it("whose card leaves the board keeps a keyboard reader's place in its row, and says why", async () => {
    let shown = board();
    const here = await openCard("Here", () => shown);
    unfoldAll(here);
    const row = within(here).getByRole("list", { name: "Links in this card" });
    const link = within(row).getByRole("link", { name: "There" });
    link.focus();
    expect(document.activeElement).toBe(link);
    shown = {
      ...shown,
      free_cards: shown.free_cards.filter((c) => c.id !== THERE),
    };
    wrote();
    await waitFor(
      () => expect(row.textContent).toContain("A card not on the board"),
      NEXT_READ,
    );
    expect(row.contains(document.activeElement)).toBe(true);
    const said = within(here).getByText("That card left the board.");
    expect(
      said.closest("[aria-live='polite'], [role='status']"),
    ).not.toBeNull();
  });

  // Only a pick makes a link in a draft: typed syntax stays literal.
  it("in a draft's preview is only words: nothing to press until it is sent", async () => {
    // cmdk keeps the chosen row in sight; jsdom draws nothing to scroll.
    Element.prototype.scrollIntoView = () => {};
    // cmdk sizes its list by one; jsdom lays nothing out, so none ever fires.
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe(): void {}
        unobserve(): void {}
        disconnect(): void {}
      },
    );
    await openHere();
    openPinnedBox();
    const form = screen.getByTestId("kanban-comment-form");
    const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
    box.focus();
    for (const value of ["[", "[["]) {
      fireEvent.change(box, {
        target: { value, selectionStart: value.length },
      });
    }
    const input = (await within(form).findByRole("combobox", {
      name: "Link to",
    })) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "There" } });
    // Return waits for the list the typed words asked for. This desktop lists
    // "There" for every query, so the row alone does not say that list landed.
    const list = within(form).getByRole("listbox", {
      name: "What you can link",
    });
    await waitFor(() => {
      expect(list.hasAttribute("aria-busy")).toBe(false);
      expect(
        document.getElementById(
          input.getAttribute("aria-activedescendant") ?? "",
        )?.textContent,
      ).toContain("There");
    });
    fireEvent.keyDown(input, { key: "Enter" });
    // The box shows the link as its words, marked; the text sent keeps the link.
    await waitFor(() =>
      expect(
        [...form.querySelectorAll("[data-link-shown]")].map(
          (m) => m.textContent,
        ),
      ).toContain("There"),
    );

    const preview = draftPreview(form);
    expect(within(preview).getByText("There")).toBeTruthy();
    expect(preview.textContent).not.toContain("./ref/");
    expect(
      preview.querySelectorAll(
        "a, button, [role=link], [role=button], [tabindex]",
      ),
    ).toHaveLength(0);

    // Words in the preview, yet still the link once it is sent.
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
    await waitFor(() => expect(sent("hylla_card_comment")).toHaveLength(1));
    const request = sent("hylla_card_comment")[0].request as {
      text: string;
      links?: unknown;
    };
    expect(request.text).toBe("[There](./ref/r1)");
    expect(request.links).toEqual([
      { key: "r1", target: { kind: "card", id: THERE } },
    ]);
  });

  it("typed in a draft stays as written, in the box and its preview", async () => {
    await openHere();
    openPinnedBox();
    const form = screen.getByTestId("kanban-comment-form");
    const box = within(form).getByRole("textbox") as HTMLTextAreaElement;
    const typed = "[their reply](./ref/r1)";
    fireEvent.change(box, { target: { value: typed } });
    expect(box.value).toBe(typed);
    const preview = draftPreview(form);
    expect(preview.textContent).toContain(typed);
    expect(
      preview.querySelectorAll("a, button, [role=link], [role=button]"),
    ).toHaveLength(0);
  });
});
