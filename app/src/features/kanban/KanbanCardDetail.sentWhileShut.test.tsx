// @vitest-environment jsdom

import { installDeviceDrafts, readFieldDraft } from "@/lib/fieldDraft";
import type { DraftTarget, KanbanFreeCard } from "@/lib/hylla";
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
import { afterEach, describe, expect, it, vi } from "vitest";
import { DraftBoard } from "./boardDraft.test-support";
import { replyDesktop } from "./desktop.test-support";
import { commentDraftKey, KanbanCardDetail } from "./KanbanCardDetail";
import { answerDraftKey } from "./keptText";
import { openPinnedBox } from "./pinnedBox.test-support";
import { boardCard, CARD, DEFAULT_TO, ME } from "./recipients.test-support";
import { keptBefore, SHUT } from "./shutStore.test-support";

// The card and Hylla's own client run for real; only the desktop answers,
// through Tauri's IPC mock, its draft store kept by `DraftBoard`.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

afterEach(() => {
  cleanup();
  clearMocks();
  installDeviceDrafts(null);
});

/**
 * A comment or reply sent while this device's drafts are shut: the board's
 * copy of the sent words goes with the send, and the box stays empty once
 * the drafts open.
 */

const QUESTION = "q-open";

function asked(): KanbanFreeCard {
  return boardCard({
    questions: [
      {
        id: QUESTION,
        author: "builder",
        title: "Ready?",
        body: "",
        caused_by: null,
        answers: [],
      },
    ],
  });
}

function shown(board: DraftBoard, card: KanbanFreeCard) {
  const d = replyDesktop(
    () => ({
      answer_id: "hylla.work@main/answer/new",
      run_id: null,
      step_key: null,
      run_status: null,
    }),
    undefined,
    {
      ...board.answers(),
      hylla_card_comment: () => ({
        node_id: "hylla.work@main/comment/new",
        card_id: CARD,
        attached: 0,
      }),
    },
  );
  render(
    <KanbanCardDetail
      card={card}
      person={ME}
      recipientsDefault={DEFAULT_TO}
      client={d.client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
  openPinnedBox();
  return d;
}

const pause = (ms: number) => act(() => new Promise((r) => setTimeout(r, ms)));
/** The words a box shows; "" once it is gone, as an answered reply's is. */
const wordsIn = (id: string) => {
  const form = screen.queryByTestId(id);
  return form === null
    ? ""
    : (within(form).getByRole("textbox") as HTMLTextAreaElement).value;
};

const BOXES = [
  {
    name: "comment",
    card: () => boardCard(),
    form: () => screen.getByTestId("kanban-comment-form"),
    words: () => wordsIn("kanban-comment-form"),
    key: commentDraftKey(CARD),
    send: "Send comment",
    target: { card_id: CARD } as DraftTarget,
    cmd: "hylla_card_comment",
  },
  {
    name: "reply",
    card: asked,
    form: () => screen.getByTestId("kanban-answer-form"),
    words: () => wordsIn("kanban-answer-form"),
    key: answerDraftKey(CARD, QUESTION),
    send: "Send reply",
    target: { card_id: CARD, question_id: QUESTION } as DraftTarget,
    cmd: "hylla_card_answer",
  },
] as const;

for (const [state, shut] of SHUT) {
  for (const box of BOXES) {
    describe(`a ${box.name} sent while the drafts are ${state === "still opening" ? state : "not opened"}`, () => {
      it("takes the board's copy of its words away, and the box stays empty once they open", async () => {
        const open = await shut(await keptBefore(() => {}));
        const board = new DraftBoard();
        const d = shown(board, box.card());
        await waitFor(() =>
          expect(d.calls("hylla_draft_get")).toContainEqual({
            request: box.target,
          }),
        );
        fireEvent.change(within(box.form()).getByRole("textbox"), {
          target: { value: "Sent while shut" },
        });
        await waitFor(
          () => expect(board.read(box.target)?.text).toBe("Sent while shut"),
          { timeout: 3000 },
        );
        await act(async () => {
          fireEvent.click(
            within(box.form()).getByRole("button", { name: box.send }),
          );
        });
        await waitFor(() => expect(d.calls(box.cmd)).toHaveLength(1));
        await pause(800);
        expect(board.read(box.target)).toBeUndefined();
        expect(box.words()).toBe("");
        await open();
        await pause(800);
        expect(box.words()).toBe("");
        expect(readFieldDraft(box.key)).toBe("");
        expect(board.read(box.target)).toBeUndefined();
      });
    });
  }
}
