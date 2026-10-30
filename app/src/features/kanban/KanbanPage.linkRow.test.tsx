// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanEntry, KanbanFreeCard } from "@/lib/hylla";
import { pendingQuestion, settleQuestion } from "@/lib/questionLink";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import axe from "axe-core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Answer, desktop } from "./desktop.test-support";
import KanbanPage from "./KanbanPage";

// The page and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`).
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
 * Under each item that links anything, a row lists ALL of its links, those
 * its words leave out too (DL-644, C5.6): a file, a card or a comment is a
 * link; a person is their name beside a person mark, with nothing to press.
 * An at-sign name is marked while that name is on the card, worked out as it
 * is drawn (C5.5). Whether a linked file changed is asked once per card
 * open, and again only when the board says the card changed (C6).
 */

const HERE = "hylla.work@main/card/here";
const THERE = "hylla.work@main/card/there";
const THERE_COMMENT = "hylla.work@main/comment/there-1";
const FILE_ID = "hylla.work@main/attachment/attachment-rs";
const ORCH_ID = "0b7a4e9e-3a52-4c5e-9d0e-6f1a2b3c4d5e";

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
    touched_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
    writers: ["lead", "builder"],
    ...over,
  };
}

const FILE_LINK = {
  key: "r1",
  target: {
    kind: "file" as const,
    attachment_id: FILE_ID,
    lines: { start: 540, end: 585 },
  },
};

function linkingComment(): KanbanEntry {
  return {
    id: "hylla.work@main/comment/here-1",
    kind: "comment",
    author: "builder",
    to: ["developer"],
    body: "The read refuses a file that changed: see [attachment.rs L540–585](./ref/r1). [@orchestrator](./ref/p1) please check the size limit. I asked @planner too.",
    attachments: [
      {
        attachment_id: FILE_ID,
        file_name: "attachment.rs",
        size: 4096,
        sha256: "0".repeat(64),
        media_type: "text/plain",
        author: "builder",
      },
    ],
    links: [
      FILE_LINK,
      { key: "c1", target: { kind: "card", id: THERE } },
      { key: "m1", target: { kind: "comment", id: THERE_COMMENT } },
      {
        key: "p1",
        target: { kind: "person", id: ORCH_ID, name: "orchestrator" },
      },
    ],
  };
}

function board(more: KanbanEntry[] = [], touched = 1): KanbanBoard {
  return {
    columns: [{ name: "backlog", position: 0 }],
    runs: [],
    cards: [],
    free_cards: [
      card({
        to: ["orchestrator"],
        touched_seq: touched,
        body: "The card's own text.",
        links: [{ key: "c1", target: { kind: "card", id: THERE } }],
        comments: [linkingComment(), ...more],
        questions: [
          {
            id: "hylla.work@main/question/here-q",
            author: "lead",
            title: "Which one?",
            body: "",
            caused_by: null,
            links: [
              { key: "q1", target: { kind: "comment", id: THERE_COMMENT } },
            ],
            answers: [
              {
                id: "hylla.work@main/answer/here-a",
                kind: "answer",
                author: "developer",
                body: "That one.",
                links: [{ key: "a1", target: { kind: "card", id: THERE } }],
              },
            ],
          },
        ],
        outcomes: [
          {
            id: "hylla.work@main/outcome/here-o",
            kind: "outcome",
            author: "lead",
            body: "Done.",
            links: [{ key: "o1", target: { kind: "card", id: THERE } }],
          },
        ],
      }),
      card({
        id: THERE,
        title: "Attachments ride the board",
        comments: [
          {
            id: THERE_COMMENT,
            kind: "comment",
            author: "lead",
            body: "The rule.",
          },
        ],
      }),
    ],
    person: "developer",
    recipients_default: ["lead"],
  };
}

const EDITED: Answer = () => ({
  files: [
    {
      attachment_id: FILE_ID,
      changed: { state: "edited" },
      trust_required: false,
    },
  ],
});

async function openHere(answers: Record<string, Answer> = {}) {
  const d = desktop({
    hylla_kanban_board: () => board(),
    hylla_link_status: EDITED,
    ...answers,
  });
  render(<KanbanPage client={d.client} />);
  fireEvent.click(await screen.findByRole("button", { name: /^Open Here/ }));
  const here = await screen.findByRole("region", { name: "Here" });
  for (const b of within(here).queryAllByRole("button", { name: /^Show / })) {
    if (b.getAttribute("aria-expanded") === "false") fireEvent.click(b);
  }
  return { here, ...d };
}

describe("the link row under an item", () => {
  it("lists every link the comment makes, those its words leave out too", async () => {
    const { here } = await openHere();
    const row = await within(here).findByRole("list", {
      name: "Links in this comment",
    });
    const links = within(row).getAllByRole("link");
    expect(links.map((l) => l.textContent)).toEqual([
      "attachment.rsL540–585lines 540 to 585",
      "Attachments ride the board",
      "Comment by lead on Attachments ride the board",
    ]);
    expect(links[0]?.getAttribute("href")).not.toBeNull();
    // A person is their name, with nothing to press or tab to.
    const person = within(row).getByText("orchestrator").closest("li");
    expect(person).not.toBeNull();
    expect(
      person?.querySelectorAll("a, button, [role], [tabindex]") ?? [],
    ).toHaveLength(0);
    expect(within(row).getAllByRole("listitem")).toHaveLength(4);
  });

  it("is under every item that links: the card, a question, a reply, an outcome", async () => {
    const { here } = await openHere();
    for (const kind of ["card", "question", "reply", "outcome"]) {
      const row = await within(here).findByRole("list", {
        name: `Links in this ${kind}`,
      });
      expect(within(row).getAllByRole("link").length).toBeGreaterThan(0);
    }
  });

  it("opens what a link names, as a link in the words does", async () => {
    const { here } = await openHere();
    const row = await within(here).findByRole("list", {
      name: "Links in this comment",
    });
    fireEvent.click(
      within(row).getByRole("link", { name: "Attachments ride the board" }),
    );
    await screen.findByRole("region", { name: "Attachments ride the board" });
  });

  it("is a list axe accepts: roles allowed, list items only in lists", async () => {
    const { here } = await openHere();
    const rows = await within(here).findAllByRole("list", {
      name: /^Links in this /,
    });
    expect(rows.length).toBe(5);
    for (const row of rows) {
      const result = await axe.run(row, {
        runOnly: ["aria-allowed-role", "list", "listitem"],
      });
      expect(result.violations.map((v) => v.id)).toEqual([]);
      expect(result.incomplete.map((v) => v.id)).toEqual([]);
      expect(result.passes.map((p) => p.id).sort()).toEqual([
        "list",
        "listitem",
      ]);
      // No element in the row takes a role of its own, so there is none
      // for axe to refuse; a role added later is judged here.
      expect(result.inapplicable.map((r) => r.id)).toEqual([
        "aria-allowed-role",
      ]);
      expect(row.querySelectorAll("[role]")).toHaveLength(0);
    }
  });
});

describe("a mention in a comment", () => {
  it("is marked only where the comment holds a person link, never read out of typed text, even once the typed name joins the card (DL-681 item 2)", async () => {
    let now = board();
    const { here, wrote } = await openHere({ hylla_kanban_board: () => now });
    const comment = here.querySelector<HTMLElement>(
      '[data-entry-id="hylla.work@main/comment/here-1"]',
    );
    expect(comment).not.toBeNull();
    const marked = () =>
      [...(comment?.querySelectorAll("[data-at-name]") ?? [])].map(
        (el) => el.textContent,
      );
    await waitFor(() => expect(marked()).toEqual(["@orchestrator"]));

    // A later comment sends to planner: planner is on the card now.
    now = board(
      [
        {
          id: "hylla.work@main/comment/here-2",
          kind: "comment",
          author: "lead",
          to: ["planner"],
          body: "Over to you.",
        },
      ],
      2,
    );
    wrote();
    await waitFor(
      () =>
        expect(
          here.querySelector(
            '[data-entry-id="hylla.work@main/comment/here-2"]',
          ),
        ).not.toBeNull(),
      { timeout: 4000 },
    );
    expect(marked()).toEqual(["@orchestrator"]);
    expect(comment?.textContent).toContain("I asked @planner too.");
  });
});

describe("whether a linked file changed", () => {
  it("is said beside the file in the row", async () => {
    const { here } = await openHere();
    const row = await within(here).findByRole("list", {
      name: "Links in this comment",
    });
    expect(
      await within(row).findByText("Changed since this link"),
    ).toBeTruthy();
  });

  it("says it cannot be checked offline, when the computer can't be reached", async () => {
    const { here } = await openHere({
      hylla_link_status: () => {
        throw { name: "RemoteError", kind: "disconnected" };
      },
    });
    const row = await within(here).findByRole("list", {
      name: "Links in this comment",
    });
    expect(
      await within(row).findByText("Can't check while offline"),
    ).toBeTruthy();
  });
});
