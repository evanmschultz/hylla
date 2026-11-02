// @vitest-environment jsdom

import {
  answerAttachments,
  FakeAttachments,
} from "@/features/attachments/attachmentBoundary.test-support";
import { INK_DISCARD } from "@/features/ink/handwriting";
import { resetKeptInkForTests } from "@/features/ink/keptInk";
import {
  attachedPicture,
  freshInkPath,
  keptInkAnswers,
  later,
  longEnoughToHash,
  onAnIpad,
  writeByHand,
} from "@/features/ink/keptInk.test-support";
import { useLeftInk } from "@/features/ink/leftInk";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import { HyllaClientError, type KanbanFreeCard } from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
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
import { type Answer, desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

// The card, its reply and comment boxes and Hylla's own client run for real;
// the desktop and the iPad's ink plugin answer through Tauri's IPC mock, at
// the true boundary.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  // Until a test's own desktop answers, a command is refused, never null.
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
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  useWorkingFolder.getState().set(null);
  useLeftInk.setState({ left: [] });
  resetKeptInkForTests();
});

const CARD = "hylla.work@main/card/ink";
const Q = "hylla.work@main/question/ink";

function boardCard(): KanbanFreeCard {
  return {
    id: CARD,
    title: "Ink",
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
    to: ["lead"],
  };
}

const COMMENT_SAVED = {
  node_id: "hylla.work@main/comment/c",
  card_id: CARD,
  attached: 1,
};
const ANSWER_SAVED = {
  answer_id: "hylla.work@main/answer/a",
  run_id: null,
  step_key: null,
  run_status: null,
};

/** A write that answers only when the test lets it, noting when it did. */
function held(order: string[], said: string, outcome: unknown) {
  const landed = later();
  const answer: Answer = async () => {
    await landed.promise;
    order.push(said);
    return outcome;
  };
  return { answer, land: () => landed.resolve() };
}

/**
 * The card open on an iPad, with a picture attached in the reply box or,
 * after Comment instead, in the comment box: in its files, past every check.
 */
async function withAttached(
  box: "reply" | "comment",
  desk: { comment?: Answer; answer?: Answer; order?: string[] },
) {
  const inkPath = freshInkPath(box);
  onAnIpad();
  const d = desktop({
    hylla_card_comment: desk.comment ?? (() => COMMENT_SAVED),
    hylla_card_answer: desk.answer ?? (() => ANSWER_SAVED),
    ...keptInkAnswers({ pictures: [inkPath], order: desk.order }),
  });
  answerAttachments(new FakeAttachments("/work/hylla", true));
  const onAnswered = vi.fn();
  const onStale = vi.fn();
  render(
    <KanbanCardDetail
      card={boardCard()}
      person="developer"
      recipientsDefault={["lead"]}
      client={d.client}
      onAnswered={onAnswered}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
      onStale={onStale}
    />,
  );
  openPinnedBox();
  if (box === "comment") {
    fireEvent.click(screen.getByRole("button", { name: "Comment instead" }));
  }
  const form = screen.getByTestId(
    box === "reply" ? "kanban-answer-form" : "kanban-comment-form",
  );
  await writeByHand(form);
  await attachedPicture(
    form,
    box === "reply" ? "kanban-answer-files" : "kanban-comment-files",
  );
  const send = within(form).getByRole("button", {
    name: box === "reply" ? "Send reply" : "Send comment",
  });
  await waitFor(() => expect(send.hasAttribute("aria-disabled")).toBe(false));
  return { d, form, send, inkPath, onAnswered, onStale };
}

const sentPaths = (call: Record<string, unknown> | undefined): string[] =>
  (call?.request as { attachments?: string[] } | undefined)?.attachments ?? [];

describe("the iPad's copy of a picture sent with a comment", () => {
  it("goes only after the comment carrying it is saved", async () => {
    const order: string[] = [];
    const comment = held(order, "comment saved", COMMENT_SAVED);
    const p = await withAttached("comment", { comment: comment.answer, order });
    fireEvent.click(p.send);
    await waitFor(() =>
      expect(p.d.calls("hylla_card_comment")).toHaveLength(1),
    );
    expect(sentPaths(p.d.calls("hylla_card_comment")[0])).toEqual([
      expect.stringMatching(/\/\.hylla\/attachments\/Handwriting .*\.png$/),
    ]);
    await longEnoughToHash();
    // Sent is not saved: nothing may go before the comment is.
    expect(order).toEqual([]);
    await act(async () => comment.land());
    await waitFor(() =>
      expect(order).toEqual(["comment saved", `discard ${p.inkPath}`]),
    );
    expect(p.d.calls(INK_DISCARD)).toEqual([{ path: p.inkPath }]);
  });

  // No reply settles nothing: the comment may land later, or never.
  it("stays when the comment gets no reply", async () => {
    const p = await withAttached("comment", {
      comment: () => {
        throw new HyllaClientError(
          "tauri",
          "invoke hylla_card_comment timed out after 60000ms",
          { timeoutMs: 60_000 },
        );
      },
    });
    fireEvent.click(p.send);
    const alert = await within(p.form).findByRole("alert");
    expect(alert.textContent).toContain("No reply yet");
    await longEnoughToHash();
    expect(p.d.calls(INK_DISCARD)).toEqual([]);
  });

  // A refusal is the desktop saying the comment was not written, so nothing
  // it carried has landed anywhere.
  it("stays when the comment is refused", async () => {
    const p = await withAttached("comment", {
      comment: () => {
        throw {
          error: "Hylla will not attach this file: no file exists there.",
          detail: "The attachment is not on the disk.",
        };
      },
    });
    fireEvent.click(p.send);
    const alert = await within(p.form).findByRole("alert");
    expect(alert.textContent).toContain("Comment not saved");
    expect(sentPaths(p.d.calls("hylla_card_comment")[0])).toHaveLength(1);
    await longEnoughToHash();
    expect(p.d.calls(INK_DISCARD)).toEqual([]);
  });
});

describe("the iPad's copy of a picture sent with a reply", () => {
  it("goes only after the reply carrying it is saved", async () => {
    const order: string[] = [];
    const answer = held(order, "reply saved", ANSWER_SAVED);
    const p = await withAttached("reply", { answer: answer.answer, order });
    fireEvent.click(p.send);
    await waitFor(() => expect(p.d.calls("hylla_card_answer")).toHaveLength(1));
    expect(sentPaths(p.d.calls("hylla_card_answer")[0])).toEqual([
      expect.stringMatching(/\/\.hylla\/attachments\/Handwriting .*\.png$/),
    ]);
    await longEnoughToHash();
    // Sent is not saved: nothing may go before the reply is.
    expect(order).toEqual([]);
    await act(async () => answer.land());
    await waitFor(() => expect(p.onAnswered).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(order).toEqual(["reply saved", `discard ${p.inkPath}`]),
    );
    expect(p.d.calls(INK_DISCARD)).toEqual([{ path: p.inkPath }]);
  });

  // The reply box then checks the board, and a later read that finds the
  // question answered cannot say the answer was this one, with this file.
  it("stays when the reply gets no reply, while the board is checked", async () => {
    const p = await withAttached("reply", {
      answer: () => {
        throw new HyllaClientError(
          "tauri",
          "invoke hylla_card_answer timed out after 60000ms",
          { timeoutMs: 60_000 },
        );
      },
    });
    fireEvent.click(p.send);
    await screen.findByTestId("kanban-answer-checking");
    expect(p.onAnswered).not.toHaveBeenCalled();
    await longEnoughToHash();
    expect(p.d.calls(INK_DISCARD)).toEqual([]);
  });
});
