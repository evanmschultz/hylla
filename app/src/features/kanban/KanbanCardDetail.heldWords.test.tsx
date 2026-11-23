// @vitest-environment jsdom

import { DeviceDrafts } from "@/lib/deviceDrafts";
import {
  fieldDraftKey,
  fieldPlace,
  installDeviceDrafts,
  readFieldDraft,
  writeFieldDraft,
} from "@/lib/fieldDraft";
import { MemoryRecoveryStore } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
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
import type { ComponentProps } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { replyDesktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { answerDraftKey } from "./keptText";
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

afterEach(() => {
  cleanup();
  clearMocks();
  installDeviceDrafts(null);
});

/**
 * Words typed while a box's store is shut are held on the page, not kept:
 * the card counts them as typed, and a box it cannot read is "not known",
 * never "nothing typed".
 */

const QUESTION = "q-open";
const COMMENT = fieldDraftKey("board-comment", CARD);

function asked(answered = false): KanbanFreeCard {
  return boardCard({
    questions: [
      {
        id: QUESTION,
        author: "builder",
        title: "Ready?",
        body: "",
        caused_by: null,
        answers: answered
          ? [{ id: "a1", author: ME, body: "Yes, ready." }]
          : [],
      },
    ],
  });
}

function shown(card: KanbanFreeCard) {
  const d = replyDesktop(() => ({
    answer_id: "hylla.work@main/answer/new",
    run_id: null,
    step_key: null,
    run_status: null,
  }));
  const props = (
    over: Partial<ComponentProps<typeof KanbanCardDetail>>,
  ): ComponentProps<typeof KanbanCardDetail> => ({
    card,
    person: ME,
    recipientsDefault: DEFAULT_TO,
    client: d.client,
    onAnswered: vi.fn(),
    onClose: vi.fn(),
    onDeleted: vi.fn(),
    onArchived: vi.fn(),
    onMoved: vi.fn(),
    ...over,
  });
  const view = render(<KanbanCardDetail {...props({})} />);
  openPinnedBox();
  return {
    again: (over: Partial<ComponentProps<typeof KanbanCardDetail>>) =>
      view.rerender(<KanbanCardDetail {...props(over)} />),
  };
}

/**
 * A store that opened with the comment box's record unreadable: every other
 * box is read, that one is paused, and may keep words from before.
 */
async function commentUnreadable(): Promise<void> {
  const store = new MemoryRecoveryStore();
  store.unreadable.push({
    file: "comment.json",
    key: fieldPlace(COMMENT).box,
    why: "the file is damaged",
  });
  const drafts = new DeviceDrafts(store);
  installDeviceDrafts(drafts);
  await drafts.load();
}

const goneAsk = () =>
  screen.getByRole("alertdialog", {
    name: "This card is no longer on the board",
  });

describe("a card that leaves the board while its comment box cannot be read", () => {
  it("counts a comment typed meanwhile as typed", async () => {
    await commentUnreadable();
    const page = shown(boardCard());
    fireEvent.change(
      within(screen.getByTestId("kanban-comment-form")).getByRole("textbox"),
      { target: { value: "Held on the page" } },
    );
    page.again({ gone: true });
    const ask = goneAsk();
    expect(ask.textContent).not.toContain("Nothing you typed is kept here.");
    expect(ask.textContent).toContain("What you typed is kept here to copy.");
  });

  it("says it could not check, not that nothing was typed", async () => {
    await commentUnreadable();
    const page = shown(boardCard());
    page.again({ gone: true });
    const ask = goneAsk();
    expect(ask.textContent).not.toContain("Nothing you typed is kept here.");
    expect(ask.textContent).toContain(
      "Hylla could not check for text you typed.",
    );
  });
});

for (const [state, shut] of SHUT) {
  describe(`a reply that landed, typed while the drafts ${state === "still opening" ? "are still opening" : "did not open"}`, () => {
    it("is not kept once they open: it was sent", async () => {
      const open = await shut(await keptBefore(() => {}));
      const page = shown(asked());
      fireEvent.change(
        within(screen.getByTestId("kanban-answer-form")).getByRole("textbox"),
        { target: { value: "Yes, ready." } },
      );
      // The send gave up; the board then shows the reply as landed.
      page.again({ card: asked(true) });
      await open();
      page.again({ card: asked(true), reads: 1 });
      await waitFor(() =>
        expect(readFieldDraft(answerDraftKey(CARD, QUESTION))).toBe(""),
      );
    });

    it("leaves words kept from before alone until they can be read", async () => {
      const open = await shut(
        await keptBefore(() =>
          writeFieldDraft(answerDraftKey(CARD, QUESTION), "Yes, ready."),
        ),
      );
      const page = shown(asked(true));
      page.again({ card: asked(true), reads: 1 });
      await act(async () => {});
      await open();
      page.again({ card: asked(true), reads: 2 });
      // Read once open: the words are the reply that landed, so they go.
      await waitFor(() =>
        expect(readFieldDraft(answerDraftKey(CARD, QUESTION))).toBe(""),
      );
    });
  });
}
