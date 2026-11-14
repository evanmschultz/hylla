// @vitest-environment jsdom

import { DeviceDrafts } from "@/lib/deviceDrafts";
import {
  fieldPlace,
  installDeviceDrafts,
  writeFieldDraft,
} from "@/lib/fieldDraft";
import {
  MemoryRecoveryStore,
  stubDraftStorage,
} from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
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
import { DraftBoard, emptyBoard } from "./boardDraft.test-support";
import { desktop } from "./desktop.test-support";
import { commentDraftKey, KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

// The card and Hylla's own client run for real; the desktop answers through
// Tauri's IPC mock, its draft store kept by `DraftBoard`.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * On a card with an open question the box starts on the question's answer.
 * A comment this device keeps for the card is never out of sight with no
 * word: a line over the answer box says it is there, and shows it.
 */

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  installDeviceDrafts(null);
});

const CARD = "hylla.work@main/card/unsent";
const Q = "hylla.work@main/question/which";
const ME = "developer";
const LINE = "You have an unsent comment on this card.";
const COMMENT = "A comment typed before, not sent";

function card(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Unsent words",
    column: "waiting_on_human",
    branch: null,
    body: "",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [
      {
        id: Q,
        author: "orchestrator",
        title: null,
        body: "Which layout?",
        caused_by: null,
        answers: [],
      },
    ],
    outcomes: [],
    writers: [ME, "orchestrator"],
    to: ["orchestrator"],
  };
}

function panel(): void {
  const board = new DraftBoard();
  const d = desktop({
    ...board.answers(),
    hylla_kanban_board: () => emptyBoard(),
  });
  render(
    <KanbanCardDetail
      card={card()}
      person={ME}
      recipientsDefault={[]}
      client={d.client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
  openPinnedBox();
}

const answerForm = () => screen.getByTestId("kanban-answer-form");

describe("a kept comment on a card whose box is on a question", () => {
  it("is said over the answer box, and its button shows the comment box with the words", () => {
    writeFieldDraft(commentDraftKey(CARD), COMMENT);
    panel();
    const form = answerForm();
    expect(form.textContent).toContain(LINE);
    const show = within(form).getByRole("button", { name: "Show my comment" });
    // It takes no focus as it shows.
    expect(document.activeElement).not.toBe(show);
    fireEvent.click(show);
    const comment = screen.getByTestId("kanban-comment-form");
    expect(
      (within(comment).getByRole("textbox") as HTMLTextAreaElement).value,
    ).toBe(COMMENT);
    // The comment box itself shown: nothing is said.
    expect(document.body.textContent).not.toContain(LINE);
  });

  it("is not said when no comment is kept, nor for blank words", () => {
    writeFieldDraft(commentDraftKey(CARD), "   ");
    panel();
    expect(answerForm()).toBeTruthy();
    expect(document.body.textContent).not.toContain(LINE);
    expect(screen.queryByRole("button", { name: "Show my comment" })).toBe(
      null,
    );
  });

  it("is not said while this device's drafts are still opening, and is once they open", async () => {
    const store = new MemoryRecoveryStore();
    await store.recoveryWrite({
      key: fieldPlace(commentDraftKey(CARD)).box,
      generation: { epoch: 1, seq: 1 },
      body: { text: COMMENT },
    });
    let answer = (): void => {};
    const answered = new Promise<void>((r) => {
      answer = r;
    });
    const load = store.recoveryLoad.bind(store);
    store.recoveryLoad = async () => {
      await answered;
      return load();
    };
    const drafts = new DeviceDrafts(store);
    installDeviceDrafts(drafts);
    void drafts.load();
    panel();
    expect(answerForm()).toBeTruthy();
    expect(document.body.textContent).not.toContain(LINE);

    await act(async () => {
      answer();
      await drafts.load();
    });
    expect(answerForm().textContent).toContain(LINE);
  });
});
