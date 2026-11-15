// @vitest-environment jsdom

import {
  fieldDraftKey,
  installDeviceDrafts,
  writeFieldDrafts,
} from "@/lib/fieldDraft";
import type { HyllaClient, KanbanFreeCard, LinkRequest } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { Profiler } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DraftBoard, emptyBoard } from "./boardDraft.test-support";
import { desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { linksKey } from "./keptLinks";
import { answerToKey, commentToKey, keepRecipients } from "./keptRecipients";
import { openPinnedBox } from "./pinnedBox.test-support";
import { keptBefore, SHUT } from "./shutStore.test-support";
import { useKanbanBoard } from "./useKanbanBoard";

// The card and Hylla's own client run for real; the desktop answers through
// Tauri's IPC mock, its draft store kept by `DraftBoard`.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

// The links each box holds are not on the screen: each box's last draw of
// them is noted here, and read at every commit. Nothing else changes.
const linksDrawn = vi.hoisted(() => new Map<string, unknown>());
vi.mock("./keptLinks", async (real) => {
  const kept = await real<typeof import("./keptLinks")>();
  return {
    ...kept,
    useKeptLinks: (textKey: string) => {
      const out = kept.useKeptLinks(textKey);
      linksDrawn.set(textKey, out[0]);
      return out;
    },
  };
});

/**
 * A board draft taken into a box while this device's drafts are shut, then
 * the drafts open holding the box's own copy from an earlier run. No commit
 * may show one copy's words with the other's links or To.
 */

afterEach(() => {
  cleanup();
  clearMocks();
  installDeviceDrafts(null);
  linksDrawn.clear();
});

const CARD = "hylla.work@main/card/one-copy";
const QUESTION = "q-open";
const ME = "developer";
const ORCH = "orchestrator";

const MINE: LinkRequest[] = [
  { key: "r1", target: { kind: "person", name: "planner" } },
];
const BOARDS: LinkRequest[] = [
  { key: "r1", target: { kind: "person", name: "builder" } },
];

function card(questions: KanbanFreeCard["questions"]): KanbanFreeCard {
  return {
    id: CARD,
    title: "One copy",
    column: "todo",
    branch: null,
    body: "",
    version: "v1",
    author: ORCH,
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions,
    outcomes: [],
    writers: [ORCH],
    to: [],
  };
}

const ASKED = card([
  {
    id: QUESTION,
    author: ORCH,
    title: "Ready?",
    body: "",
    caused_by: null,
    answers: [],
  },
]);

function Watch({ client }: { client: HyllaClient }): null {
  useKanbanBoard(client, 150);
  return null;
}

type Copy = "mine" | "board" | "none" | "other";
interface Drawn {
  text: Copy;
  links: Copy;
  to: Copy;
}

/** Which copy a box's words come from. */
const textOf = (value: string): Copy =>
  value === ""
    ? "none"
    : value.startsWith("Mine")
      ? "mine"
      : value.startsWith("Board")
        ? "board"
        : "other";

const linksOf = (links: unknown): Copy =>
  JSON.stringify(links) === JSON.stringify(MINE)
    ? "mine"
    : JSON.stringify(links) === JSON.stringify(BOARDS)
      ? "board"
      : JSON.stringify(links ?? []) === "[]"
        ? "none"
        : "other";

const toOf = (names: string[]): Copy =>
  JSON.stringify(names) === JSON.stringify(["planner"])
    ? "mine"
    : JSON.stringify(names) === JSON.stringify(["builder"])
      ? "board"
      : "none";

const BOXES = [
  {
    name: "the comment box",
    form: "kanban-comment-form",
    shows: card([]),
    target: { card_id: CARD },
    text: fieldDraftKey("board-comment", CARD),
    to: commentToKey(CARD),
  },
  {
    name: "a reply box",
    form: "kanban-answer-form",
    shows: ASKED,
    target: { card_id: CARD, question_id: QUESTION },
    text: fieldDraftKey("board-answer", CARD, QUESTION),
    to: answerToKey(CARD, QUESTION),
  },
] as const;

for (const [state, shut] of SHUT) {
  for (const b of BOXES) {
    describe(`${b.name}, a board draft taken in while the drafts are ${state}`, () => {
      it("no commit shows one copy's words with the other's links or To", async () => {
        const open = await shut(
          await keptBefore(() => {
            writeFieldDrafts([
              [b.text, "Mine [@planner](./ref/r1) "],
              [linksKey(b.text), JSON.stringify(MINE)],
            ]);
            keepRecipients(b.to, ["planner"]);
          }),
        );
        const board = new DraftBoard();
        board.put(b.target, "Board [@builder](./ref/r1) ", ["builder"], BOARDS);
        const d = desktop({
          ...board.answers(),
          hylla_kanban_board: () => emptyBoard(),
        });
        const commits: Drawn[] = [];
        const note = (): void => {
          const form = screen.queryByTestId(b.form);
          if (form === null) return;
          const box = form.querySelector("textarea");
          const to = within(form).queryByRole("group", { name: "To" });
          commits.push({
            text: textOf(box?.value ?? ""),
            links: linksOf(linksDrawn.get(b.text)),
            to: toOf(
              [...(to?.querySelectorAll("[data-recipient]") ?? [])].map(
                (c) => c.getAttribute("data-recipient") ?? "",
              ),
            ),
          });
        };
        render(
          <>
            <Watch client={d.client} />
            <Profiler id="card" onRender={note}>
              <KanbanCardDetail
                card={b.shows}
                person={ME}
                recipientsDefault={[ORCH]}
                participants={[ORCH, "planner", "builder", ME]}
                client={d.client}
                onAnswered={vi.fn()}
                onClose={vi.fn()}
                onDeleted={vi.fn()}
                onArchived={vi.fn()}
                onMoved={vi.fn()}
              />
            </Profiler>
          </>,
        );
        openPinnedBox();
        const form = () => screen.getByTestId(b.form);
        const words = () =>
          (form().querySelector("textarea") as HTMLTextAreaElement).value;
        await waitFor(() => expect(textOf(words())).toBe("board"));
        await open();
        await waitFor(() => expect(textOf(words())).toBe("mine"));
        await act(async () => {});
        const seen = commits.map((c) => `${c.text}/${c.links}/${c.to}`);
        // Both copies were drawn, so the check below saw each of them.
        expect(seen).toContain("board/board/board");
        expect(seen).toContain("mine/mine/mine");
        const mixed = commits.filter(
          (c) => c.text !== "none" && (c.links !== c.text || c.to !== c.text),
        );
        expect(mixed, seen.join(" ")).toEqual([]);
      });
    });
  }
}
