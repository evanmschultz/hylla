// @vitest-environment jsdom

import {
  fieldDraftKey,
  installDeviceDrafts,
  writeFieldDrafts,
} from "@/lib/fieldDraft";
import type { KanbanFreeCard, LinkRequest } from "@/lib/hylla";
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
import {
  type Answer,
  type AnswerDesk,
  replyDesktop,
} from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { linksKey } from "./keptLinks";
import {
  answerToKey,
  commentToKey,
  keepRecipients,
  readKept,
} from "./keptRecipients";
import { openPinnedBox } from "./pinnedBox.test-support";
import { boardCard, CARD, DEFAULT_TO, ME } from "./recipients.test-support";
import { keptBefore, SHUT } from "./shutStore.test-support";

// The card and Hylla's own client run for real; only the desktop answers,
// through Tauri's IPC mock.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * A card's boxes shown while this device's drafts are shut, then open: a To
 * or links kept from an earlier run show once they can be read, unless the
 * person picked otherwise meanwhile; nothing kept is taken away on what a
 * shut store seemed to say.
 */

// React says so when one part sets another's state while it draws.
let said: ReturnType<typeof vi.spyOn>;
beforeEach(() => {
  said = vi.spyOn(console, "error");
});
afterEach(() => {
  const midDraw = said.mock.calls.filter((c: unknown[]) =>
    String(c[0]).includes("while rendering a different component"),
  );
  said.mockRestore();
  expect(midDraw).toEqual([]);
  cleanup();
  clearMocks();
  installDeviceDrafts(null);
});

const QUESTION = "q-open";
/** Whom the reply goes to unless picked otherwise: the asker alone. */
const REPLY_DEFAULT = ["builder"];
/** The reply's To once the person adds the default beside the asker. */
const REPLY_PICKED = ["builder", ...DEFAULT_TO];
const KEPT_TO = ["planner"];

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

/**
 * The card open; whom and what each comment and reply carried. `more`
 * answers other desktop commands.
 */
function shown(card: KanbanFreeCard, more: Record<string, Answer> = {}) {
  const answer = vi.fn<AnswerDesk>(() => ({
    answer_id: "hylla.work@main/answer/new",
    run_id: null,
    step_key: null,
    run_status: null,
  }));
  const d = replyDesktop(answer, undefined, {
    ...more,
    hylla_card_comment: () => ({
      node_id: "hylla.work@main/comment/new",
      card_id: CARD,
      attached: 0,
    }),
  });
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
  const sent = (cmd: string) =>
    d
      .calls(cmd)
      .map((c) => c.request as { to: string[]; text: string; links?: unknown });
  return {
    comments: () => sent("hylla_card_comment"),
    replies: () => sent("hylla_card_answer"),
  };
}

const commentForm = () => screen.getByTestId("kanban-comment-form");
const replyForm = () => screen.getByTestId("kanban-answer-form");

/** The names on a box's chips, in order. */
function chips(form: HTMLElement): string[] {
  const to = within(form).getByRole("group", { name: "To" });
  return [...to.querySelectorAll("[data-recipient]")].map(
    (c) => c.getAttribute("data-recipient") ?? "",
  );
}

function type(form: HTMLElement, words: string): void {
  fireEvent.change(within(form).getByRole("textbox"), {
    target: { value: words },
  });
}

async function press(form: HTMLElement, name: string): Promise<void> {
  await act(async () => {
    fireEvent.click(within(form).getByRole("button", { name }));
  });
}

/** Ticks `name` in a box's list of who gets it, and shuts the list. */
async function add(form: HTMLElement, name: string): Promise<void> {
  fireEvent.keyDown(
    within(form).getByRole("button", { name: "Add recipient" }),
    { key: "Enter" },
  );
  fireEvent.click(
    within(await screen.findByRole("menu")).getByRole("menuitemcheckbox", {
      name,
    }),
  );
  fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
}

for (const [state, shut] of SHUT) {
  describe(`a reply's To, the drafts ${state} as it shows`, () => {
    const key = answerToKey(CARD, QUESTION);
    const keeping = () => keptBefore(() => keepRecipients(key, KEPT_TO));

    it("shows the To kept from before once the drafts open, and Send carries it", async () => {
      const open = await shut(await keeping());
      const desk = shown(asked());
      expect(chips(replyForm())).toEqual(REPLY_DEFAULT);
      await open();
      await waitFor(() => expect(chips(replyForm())).toEqual(KEPT_TO));
      type(replyForm(), "Yes.");
      await press(replyForm(), "Send reply");
      await waitFor(() => expect(desk.replies()).toHaveLength(1));
      expect(desk.replies()[0].to).toEqual(KEPT_TO);
    });

    it("keeps a pick made meanwhile over the one from before once the drafts open", async () => {
      const open = await shut(await keeping());
      shown(asked());
      await add(replyForm(), DEFAULT_TO[0]);
      expect(chips(replyForm())).toEqual(REPLY_PICKED);
      await open();
      expect(chips(replyForm())).toEqual(REPLY_PICKED);
      expect(readKept(key)?.names).toEqual(REPLY_PICKED);
    });

    it("sends to whom it shows while shut, and leaves the To from before kept", async () => {
      const open = await shut(await keeping());
      const desk = shown(asked());
      type(replyForm(), "Yes.");
      await press(replyForm(), "Send reply");
      await waitFor(() => expect(desk.replies()).toHaveLength(1));
      expect(desk.replies()[0].to).toEqual(REPLY_DEFAULT);
      await open();
      expect(readKept(key)?.names).toEqual(KEPT_TO);
    });

    it("sends a pick made meanwhile, and keeps neither it nor anything new once the drafts open", async () => {
      const open = await shut(await keeping());
      const desk = shown(asked());
      await add(replyForm(), DEFAULT_TO[0]);
      type(replyForm(), "Yes.");
      await press(replyForm(), "Send reply");
      await waitFor(() => expect(desk.replies()).toHaveLength(1));
      expect(desk.replies()[0].to).toEqual(REPLY_PICKED);
      await open();
      expect(readKept(key)?.names).toEqual(KEPT_TO);
    });
  });

  describe(`the comment box, the drafts ${state} as it shows`, () => {
    const key = commentToKey(CARD);
    const keeping = () => keptBefore(() => keepRecipients(key, KEPT_TO));

    it("words typed meanwhile take no To kept from before away", async () => {
      const open = await shut(await keeping());
      const desk = shown(boardCard());
      expect(chips(commentForm())).toEqual(DEFAULT_TO);
      type(commentForm(), "Hello");
      await open();
      await waitFor(() => expect(chips(commentForm())).toEqual(KEPT_TO));
      expect(readKept(key)?.names).toEqual(KEPT_TO);
      await press(commentForm(), "Send comment");
      await waitFor(() => expect(desk.comments()).toHaveLength(1));
      expect(desk.comments()[0].to).toEqual(KEPT_TO);
    });

    it("a To picked meanwhile still wins once the drafts open", async () => {
      const open = await shut(await keeping());
      shown(boardCard());
      fireEvent.click(
        screen.getByRole("button", { name: "Respond to builder" }),
      );
      type(commentForm(), "Hello");
      expect(chips(commentForm())).toEqual(["builder"]);
      await open();
      expect(chips(commentForm())).toEqual(["builder"]);
      expect(readKept(key)?.names).toEqual(["builder"]);
    });

    // The board takes no copy here: once the drafts open, what the box shows
    // is this device's alone.
    it("a send meanwhile goes to whom it shows, and leaves the To from before kept", async () => {
      const open = await shut(await keeping());
      const desk = shown(boardCard(), {
        hylla_draft_save: () => {
          throw "the board is away";
        },
      });
      type(commentForm(), "Hello");
      await press(commentForm(), "Send comment");
      await waitFor(() => expect(desk.comments()).toHaveLength(1));
      expect(desk.comments()[0].to).toEqual(DEFAULT_TO);
      await open();
      expect(readKept(key)?.names).toEqual(KEPT_TO);
      await waitFor(() => expect(chips(commentForm())).toEqual(KEPT_TO));
    });

    it("the text and link kept from before show once the drafts open, and Send carries the link", async () => {
      const text = fieldDraftKey("board-comment", CARD);
      const link: LinkRequest = {
        key: "r1",
        target: { kind: "person", name: "planner" },
      };
      const open = await shut(
        await keptBefore(() =>
          writeFieldDrafts([
            [text, "Ask [@planner](./ref/r1) "],
            [linksKey(text), JSON.stringify([link])],
          ]),
        ),
      );
      const desk = shown(boardCard());
      await open();
      await waitFor(() =>
        expect(
          (within(commentForm()).getByRole("textbox") as HTMLTextAreaElement)
            .value,
        ).toBe("Ask @planner "),
      );
      await press(commentForm(), "Send comment");
      await waitFor(() => expect(desk.comments()).toHaveLength(1));
      expect(desk.comments()[0].links).toEqual([link]);
    });
  });
}
