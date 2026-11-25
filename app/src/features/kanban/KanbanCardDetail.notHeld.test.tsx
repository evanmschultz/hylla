// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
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
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { replyDesktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";
import { boardCard, CARD, ME } from "./recipients.test-support";
import { settingsCard } from "./settingsRequest.test-support";

// The card and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock. Installed before any module loads.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * What the core tells the sender of a comment, a reply or a decision about
 * the names it sent to: an asker kept though not running now, or names it
 * could not check. The card says it on its status line, with the names, in
 * the core's own words.
 */

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

// The core's notes, as `hylla_work::NOT_HELD_NOTE` and
// `hylla_work::NOT_READ_NOTE` say them. A reply's asker not running is kept
// with NOT_HELD. A comment from the desktop always names its recipients, so
// the core skips no default of it: it is told only NOT_READ.
const NOT_HELD =
  "nobody holds this name now; it is kept for the next agent that takes it";
const NOT_READ =
  "Hylla could not check who holds these names now; the message is stored";

const NOT_READ_TOLD = { told: { names: [], note: NOT_READ }, words: NOT_READ };

/** What the core tells of a comment from the desktop. */
const COMMENT_NOTES = [NOT_READ_TOLD];

/** What the core tells of a reply or a decision. */
const ANSWER_NOTES = [
  { told: { names: ["lead"], note: NOT_HELD }, words: `lead: ${NOT_HELD}` },
  NOT_READ_TOLD,
];

/** The card open on a desktop whose comment and reply both answer `told`. */
function panel(card: KanbanFreeCard, told: unknown) {
  const d = replyDesktop(
    () => ({
      answer_id: "hylla.work@main/answer/new",
      run_id: null,
      step_key: null,
      run_status: null,
      not_held: told,
    }),
    undefined,
    {
      hylla_card_comment: () => ({
        node_id: "hylla.work@main/comment/new",
        card_id: CARD,
        attached: 0,
        not_held: told,
      }),
    },
  );
  render(
    <KanbanCardDetail
      card={card}
      person={ME}
      recipientsDefault={["lead"]}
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

/** The card's status line, which a screen reader hears as it changes. */
function status(): HTMLElement {
  const line = screen.getByTestId("kanban-answer-status");
  expect(line.getAttribute("role")).toBe("status");
  return line;
}

describe("a comment whose names could not be checked", () => {
  it.each(COMMENT_NOTES)("says what the core told: $words", async ({
    told,
    words,
  }) => {
    const d = panel(boardCard(), told);
    const form = screen.getByTestId("kanban-comment-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Looks right." },
    });
    await act(async () => {
      fireEvent.click(
        within(form).getByRole("button", { name: "Send comment" }),
      );
    });
    expect(d.calls("hylla_card_comment")).toHaveLength(1);
    await waitFor(() =>
      expect(status().textContent).toBe(`Comment saved. ${words}`),
    );
  });

  it("says only that it is saved when the core told nothing", async () => {
    panel(boardCard(), undefined);
    const form = screen.getByTestId("kanban-comment-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Looks right." },
    });
    await act(async () => {
      fireEvent.click(
        within(form).getByRole("button", { name: "Send comment" }),
      );
    });
    await waitFor(() => expect(status().textContent).toBe("Comment saved."));
  });
});

describe("a reply that reaches an asker nobody holds", () => {
  const asked = () =>
    boardCard({
      comments: [],
      questions: [
        {
          id: "q-open",
          author: "lead",
          title: "Ready?",
          body: "",
          caused_by: null,
          answers: [],
        },
      ],
    });

  it.each(ANSWER_NOTES)("says what the core told: $words", async ({
    told,
    words,
  }) => {
    const d = panel(asked(), told);
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Yes." },
    });
    await act(async () => {
      fireEvent.click(within(form).getByRole("button", { name: "Send reply" }));
    });
    expect(d.calls("hylla_card_answer")).toHaveLength(1);
    await waitFor(() =>
      expect(status().textContent).toBe(`Reply saved. ${words}`),
    );
  });
});

describe("a decision that reaches a name nobody holds", () => {
  it.each(ANSWER_NOTES)("says what the core told: $words", async ({
    told,
    words,
  }) => {
    const d = panel(settingsCard(), told);
    const form = screen.getByTestId("kanban-answer-form");
    await act(async () => {
      fireEvent.click(within(form).getByRole("button", { name: "Approve" }));
    });
    expect(d.calls("hylla_card_answer")).toHaveLength(1);
    await waitFor(() =>
      expect(status().textContent).toBe(
        `Approved: 2 changes applied. ${words}`,
      ),
    );
  });
});
