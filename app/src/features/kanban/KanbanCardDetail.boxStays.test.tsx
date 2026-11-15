// @vitest-environment jsdom

import { DeviceDrafts } from "@/lib/deviceDrafts";
import { installDeviceDrafts } from "@/lib/fieldDraft";
import { MemoryRecoveryStore } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard, KanbanQuestion } from "@/lib/hylla";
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
import { type AnswerDesk, replyDesktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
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
 * A board read never moves the pinned box from under what is being typed,
 * though this device's drafts are shut and hold the words only on screen.
 */

afterEach(() => {
  cleanup();
  clearMocks();
  installDeviceDrafts(null);
});

const QUESTION = "q-new";

function question(answered: boolean): KanbanQuestion {
  return {
    id: QUESTION,
    author: "builder",
    title: "Ready?",
    body: "",
    caused_by: null,
    answers: answered
      ? [{ id: "a-elsewhere", author: ME, body: "Yes, from the phone." }]
      : [],
  };
}

const plain = (): KanbanFreeCard => boardCard();
const asked = (): KanbanFreeCard => boardCard({ questions: [question(false)] });
const answered = (): KanbanFreeCard =>
  boardCard({ questions: [question(true)] });

/** The card open; `show` draws it again as a board read does. */
function shown(card: KanbanFreeCard) {
  const answer = vi.fn<AnswerDesk>(() => ({
    answer_id: "hylla.work@main/answer/new",
    run_id: null,
    step_key: null,
    run_status: null,
  }));
  const d = replyDesktop(answer, undefined, {
    hylla_card_comment: () => ({
      node_id: "hylla.work@main/comment/new",
      card_id: CARD,
      attached: 0,
    }),
  });
  const page = (c: KanbanFreeCard) => (
    <KanbanCardDetail
      card={c}
      person={ME}
      recipientsDefault={DEFAULT_TO}
      participants={[...DEFAULT_TO, "planner"]}
      client={d.client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />
  );
  const view = render(page(card));
  openPinnedBox();
  return {
    show: (c: KanbanFreeCard) => view.rerender(page(c)),
    comments: () =>
      d
        .calls("hylla_card_comment")
        .map((c) => c.request as { text: string; links?: unknown }),
  };
}

const commentForm = () => screen.queryByTestId("kanban-comment-form");
const replyForm = () => screen.queryByTestId("kanban-answer-form");
const words = (form: HTMLElement | null) =>
  (form?.querySelector("textarea") as HTMLTextAreaElement).value;

function typeKeys(form: HTMLElement | null, chars: string): void {
  const box = within(form as HTMLElement).getByRole(
    "textbox",
  ) as HTMLTextAreaElement;
  for (const ch of chars) {
    box.focus();
    fireEvent.change(box, { target: { value: box.value + ch } });
  }
}

/** Types a mention of the planner and picks it: words and a link. */
function mention(form: HTMLElement | null): void {
  typeKeys(form, "Ask @plan");
  const box = within(form as HTMLElement).getByRole("textbox");
  fireEvent.keyDown(box, { key: "Enter" });
  expect(words(form)).toBe("Ask @planner ");
}

const PLANNER = [{ key: "r1", target: { kind: "person", name: "planner" } }];

for (const [state, shut] of SHUT) {
  describe(`the drafts ${state}`, () => {
    it("a comment typed with a link picked stays the box when a first question arrives", async () => {
      await shut(await keptBefore(() => {}));
      const desk = shown(plain());
      mention(commentForm());
      desk.show(asked());
      expect(replyForm()).toBeNull();
      expect(words(commentForm())).toBe("Ask @planner ");
      await act(async () => {
        fireEvent.click(
          within(commentForm() as HTMLElement).getByRole("button", {
            name: "Send comment",
          }),
        );
      });
      await waitFor(() => expect(desk.comments()).toHaveLength(1));
      expect(desk.comments()[0]).toMatchObject({
        text: "Ask [@planner](./ref/r1) ",
        links: PLANNER,
      });
    });

    // Shut, the store may keep words from before for the comment box, which
    // it shows once it opens: an empty box is not known to be empty yet.
    it("an empty comment box stays while shut, and moves once the drafts open with nothing kept", async () => {
      const open = await shut(await keptBefore(() => {}));
      const desk = shown(plain());
      desk.show(asked());
      expect(replyForm()).toBeNull();
      expect(commentForm()).not.toBeNull();
      await open();
      desk.show(asked());
      expect(commentForm()).toBeNull();
      expect(replyForm()).not.toBeNull();
    });

    it("a reply typed on a question answered elsewhere stays in its box", async () => {
      await shut(await keptBefore(() => {}));
      const desk = shown(asked());
      typeKeys(replyForm(), "Not yet");
      desk.show(answered());
      expect(commentForm()).toBeNull();
      expect(words(replyForm())).toBe("Not yet");
    });
  });
}

describe("the drafts open", () => {
  function opened(): void {
    const store = new MemoryRecoveryStore();
    store.epoch = 1;
    installDeviceDrafts(DeviceDrafts.loaded(store, 1));
  }

  it("a typed comment keeps the box when a first question arrives", () => {
    opened();
    const desk = shown(plain());
    typeKeys(commentForm(), "Hello");
    desk.show(asked());
    expect(replyForm()).toBeNull();
    expect(words(commentForm())).toBe("Hello");
  });

  it("an empty comment box moves to a first question", () => {
    opened();
    const desk = shown(plain());
    desk.show(asked());
    expect(commentForm()).toBeNull();
    expect(replyForm()).not.toBeNull();
  });

  it("a reply typed on a question answered elsewhere stays in its box", () => {
    opened();
    const desk = shown(asked());
    typeKeys(replyForm(), "Not yet");
    desk.show(answered());
    expect(commentForm()).toBeNull();
    expect(words(replyForm())).toBe("Not yet");
  });
});
