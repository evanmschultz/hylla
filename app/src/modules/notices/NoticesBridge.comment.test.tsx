// @vitest-environment jsdom

/**
 * A comment's desktop notice through the real bridge, the real board reader,
 * the real send and the real bell. Only the desktop itself is stood in, at
 * its IPC boundary, with Tauri's own mock (`@tauri-apps/api/mocks`), which
 * records every notice the desktop is handed.
 */

import { answerBoardRead, wholeChanges } from "@/lib/boardSync.test-support";
import type { KanbanBoard, KanbanEntry } from "@/lib/hylla/types";
import { useAgentStore } from "@/modules/agents/store/agentStore";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { cleanup, render } from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import type { NoticeRequest } from "./api";
import { ADDED_HEADING, COMMENT_HEADING } from "./text";

const CARD = "Release name";

function board(comments: KanbanEntry[]): KanbanBoard {
  return {
    columns: [{ name: "backlog", position: 0 }],
    runs: [],
    cards: [],
    free_cards: [
      {
        id: "hylla.work@main/card/release",
        title: CARD,
        column: "backlog",
        branch: null,
        body: "",
        version: "v1",
        author: "orchestrator",
        created_seq: 1,
        topped_seq: 1,
        updated_seq: comments.length + 1,
        comments,
        questions: [],
        outcomes: [],
      },
    ],
  };
}

const EARLIER: KanbanEntry = {
  id: "hylla.work@main/comment/earlier",
  author: "orchestrator",
  body: "Written before the app looked.",
};
const OWN: KanbanEntry = {
  id: "hylla.work@main/comment/own",
  author: "developer",
  body: "My own note.",
};
const NEW: KanbanEntry = {
  id: "hylla.work@main/comment/new",
  author: "builder",
  body: "Built it.",
};

let shown: KanbanBoard;
let mark = 0;
let reads = 0;
const posted: NoticeRequest[] = [];

function installDesktop(): void {
  mockWindows("main");
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      switch (cmd) {
        case "hylla_notices_get":
          return { notices: { question_poll_ms: 5 }, shipped: null };
        case "hylla_kanban_board_mark":
          return { mark: String(mark) };
        case "hylla_kanban_board_since":
          reads += 1;
          return wholeChanges(shown);
        case "hylla_board_sync_settings":
        case "hylla_kanban_card":
          return answerBoardRead(cmd, args, shown);
        case "hylla_notice_post":
          posted.push(args.request as NoticeRequest);
          return { desktop: "in_app", phone: "by_board", phoneError: null };
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
}

let NoticesBridge: typeof import("./NoticesBridge").NoticesBridge;
let loadNoticeBoard: typeof import("./open").loadNoticeBoard;

// Imported once the desktop is mocked: the terminal module listens for the
// desktop's events as it loads. Compiling it is slow on a loaded host, so it
// happens here with its own timeout rather than inside the test's budget.
beforeAll(async () => {
  installDesktop();
  ({ NoticesBridge } = await import("./NoticesBridge"));
  ({ loadNoticeBoard } = await import("./open"));
  clearMocks();
}, 60_000);

beforeEach(() => {
  shown = board([EARLIER]);
  installDesktop();
  useAgentStore.setState({ notifications: [] });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  posted.length = 0;
  reads = 0;
});

/** The board changes, as a write on the desktop moves its mark. */
function write(next: KanbanBoard): void {
  shown = next;
  mark += 1;
}

describe("a comment someone else writes", () => {
  it("raises one desktop notice and one bell row naming its card; his own and the ones already there raise none", async () => {
    render(
      <NoticesBridge
        tabs={[]}
        activeId={1}
        activeSpaceId="default"
        onActivate={vi.fn()}
        onShowTab={vi.fn()}
        loadBoard={loadNoticeBoard}
      />,
    );
    // The first read is the baseline: what was there is not news.
    await vi.waitFor(() => expect(reads).toBeGreaterThan(0));
    write(board([EARLIER, OWN]));
    const before = reads;
    await vi.waitFor(() => expect(reads).toBeGreaterThan(before));
    expect(posted).toEqual([]);

    write(board([EARLIER, OWN, NEW]));
    await vi.waitFor(() => expect(posted).toHaveLength(1));
    expect(posted[0]).toMatchObject({
      kind: "question",
      title: COMMENT_HEADING,
      body: CARD,
      target: { kind: "question", questionId: NEW.id },
      private: false,
    });
    expect(
      useAgentStore.getState().notifications.map((n) => ({
        kind: n.kind,
        agent: n.agent,
        title: n.title,
        questionId: n.questionId,
      })),
    ).toEqual([
      { kind: "comment", agent: "builder", title: CARD, questionId: NEW.id },
    ]);

    // Read again, it is not news twice.
    write(board([EARLIER, OWN, NEW]));
    const again = reads;
    await vi.waitFor(() => expect(reads).toBeGreaterThan(again));
    expect(posted).toHaveLength(1);
  });

  // A card in the person's own column is a draft: nothing about it leaves
  // the desktop, so no notice can carry its title to a phone's lock screen
  // (DL-574 item 3, DL-648).
  it("raises no notice for a card that is in Drafts when the comment is read", async () => {
    // A new mark, so this bridge's first read happens here.
    write(board([EARLIER]));
    render(
      <NoticesBridge
        tabs={[]}
        activeId={1}
        activeSpaceId="default"
        onActivate={vi.fn()}
        onShowTab={vi.fn()}
        loadBoard={loadNoticeBoard}
      />,
    );
    await vi.waitFor(() => expect(reads).toBeGreaterThan(0));
    const drafted = board([EARLIER, NEW]);
    drafted.columns = [
      ...drafted.columns,
      { name: "drafts", position: 1, private: true },
    ];
    drafted.free_cards = drafted.free_cards.map((c) => ({
      ...c,
      column: "drafts",
    }));
    write(drafted);
    // The control: a comment on an open card, read after it, is noticed, so
    // the read of the draft's comment is over by then.
    const LATER: KanbanEntry = {
      id: "hylla.work@main/comment/later",
      author: "builder",
      body: "On an open card.",
    };
    const open = board([LATER]);
    const opened = {
      ...open.free_cards[0],
      id: "hylla.work@main/card/open",
      title: "Open card",
    } as KanbanBoard["free_cards"][number];
    write({
      ...drafted,
      free_cards: [...drafted.free_cards, opened],
    });
    await vi.waitFor(() =>
      expect(
        posted.some(
          (p) =>
            (p.target as { questionId?: string } | undefined)?.questionId ===
            LATER.id,
        ),
      ).toBe(true),
    );
    expect(
      posted.filter(
        (p) =>
          (p.target as { questionId?: string } | undefined)?.questionId ===
          NEW.id,
      ),
    ).toEqual([]);
  });

  // A question an agent asks on a draft is held to the same rule: its notice
  // would carry the draft's title off the desktop.
  it("raises no notice for a question on a card that is in Drafts", async () => {
    write(board([EARLIER]));
    render(
      <NoticesBridge
        tabs={[]}
        activeId={1}
        activeSpaceId="default"
        onActivate={vi.fn()}
        onShowTab={vi.fn()}
        loadBoard={loadNoticeBoard}
      />,
    );
    await vi.waitFor(() => expect(reads).toBeGreaterThan(0));
    const asked = (
      id: string,
    ): KanbanBoard["free_cards"][number]["questions"][number] => ({
      id,
      author: "builder",
      title: null,
      body: "Which name?",
      caused_by: null,
      answers: [],
    });
    const DRAFTED_Q = "hylla.work@main/question/on-draft";
    const OPEN_Q = "hylla.work@main/question/on-open";
    const drafted = board([EARLIER]);
    drafted.columns = [
      ...drafted.columns,
      { name: "drafts", position: 1, private: true },
    ];
    drafted.free_cards = drafted.free_cards.map((c) => ({
      ...c,
      column: "drafts",
      questions: [asked(DRAFTED_Q)],
    }));
    write(drafted);
    // The control: a question on an open card, read after it, is noticed,
    // so the read of the draft's question is over by then.
    const opened = {
      ...board([]).free_cards[0],
      id: "hylla.work@main/card/open",
      title: "Open card",
      questions: [asked(OPEN_Q)],
    } as KanbanBoard["free_cards"][number];
    write({ ...drafted, free_cards: [...drafted.free_cards, opened] });
    const about = (id: string) =>
      posted.filter(
        (p) =>
          (p.target as { questionId?: string } | undefined)?.questionId === id,
      );
    await vi.waitFor(() => expect(about(OPEN_Q)).toHaveLength(1));
    expect(about(DRAFTED_Q)).toEqual([]);
    expect(posted.map((p) => p.body)).not.toContain(CARD);
  });
});

/** A recipients change as the board's light list carries it: no text. */
function recipients(
  key: string,
  author: string,
  added: string[],
  removed: string[] = [],
): KanbanEntry {
  return {
    id: `hylla.work@main/comment/${key}`,
    kind: "board_change",
    change: { action: "recipients", added, removed },
    author,
    body: "",
    to: added,
    notify: true,
    receipts: [],
  };
}

/** The board with these history lines on its one card, and no comments. */
function withHistory(history: KanbanEntry[]): KanbanBoard {
  const b = board([]);
  b.free_cards = b.free_cards.map((c) => ({
    ...c,
    updated_seq: history.length + 1,
    history,
  }));
  return b;
}

describe("being added to a card", () => {
  const FIRST = recipients("add-1", "orchestrator", ["developer"]);
  const SECOND = recipients("add-2", "builder", ["developer"]);

  it("raises one notice and one bell row per add, in its own words, opening the card", async () => {
    write(withHistory([]));
    render(
      <NoticesBridge
        tabs={[]}
        activeId={1}
        activeSpaceId="default"
        onActivate={vi.fn()}
        onShowTab={vi.fn()}
        loadBoard={loadNoticeBoard}
      />,
    );
    await vi.waitFor(() => expect(reads).toBeGreaterThan(0));
    // Adds of someone else, his own, and a removal raise nothing.
    write(
      withHistory([
        recipients("other", "orchestrator", ["valv"]),
        recipients("own", "developer", ["developer"]),
        recipients("off", "orchestrator", [], ["developer"]),
      ]),
    );
    const before = reads;
    await vi.waitFor(() => expect(reads).toBeGreaterThan(before));
    expect(posted).toEqual([]);

    write(withHistory([FIRST]));
    await vi.waitFor(() => expect(posted).toHaveLength(1));
    expect(posted[0]).toMatchObject({
      kind: "question",
      title: ADDED_HEADING,
      body: CARD,
      target: { kind: "question", questionId: "hylla.work@main/card/release" },
      private: false,
    });
    expect(ADDED_HEADING).toBe("You were added to a card");
    expect(posted[0].title).not.toContain("New comment");
    expect(
      useAgentStore.getState().notifications.map((n) => ({
        kind: n.kind,
        agent: n.agent,
        title: n.title,
        questionId: n.questionId,
      })),
    ).toEqual([
      {
        kind: "comment",
        agent: "orchestrator",
        title: CARD,
        questionId: "hylla.work@main/card/release",
      },
    ]);

    // Read again, the same add is not news twice.
    write(withHistory([FIRST]));
    const again = reads;
    await vi.waitFor(() => expect(reads).toBeGreaterThan(again));
    expect(posted).toHaveLength(1);

    // A second add later is news again.
    write(withHistory([FIRST, SECOND]));
    await vi.waitFor(() => expect(posted).toHaveLength(2));
    expect(posted[1]).toMatchObject({ title: ADDED_HEADING, body: CARD });
    expect(useAgentStore.getState().notifications).toHaveLength(2);
  });

  it("raises nothing for the adds already on the board when the app starts, then one for a fresh add", async () => {
    const base = board([]).free_cards[0];
    const many = (fresh: KanbanEntry[]): KanbanBoard => ({
      ...board([]),
      free_cards: Array.from({ length: 40 }, (_, i) => ({
        ...base,
        id: `hylla.work@main/card/k${i}`,
        title: `Card ${i}`,
        updated_seq: 2,
        history: [
          recipients(`old-${i}`, "orchestrator", ["developer"]),
          ...(i === 7 ? fresh : []),
        ],
      })),
    });
    write(many([]));
    render(
      <NoticesBridge
        tabs={[]}
        activeId={1}
        activeSpaceId="default"
        onActivate={vi.fn()}
        onShowTab={vi.fn()}
        loadBoard={loadNoticeBoard}
      />,
    );
    await vi.waitFor(() => expect(reads).toBeGreaterThan(0));
    const first = reads;
    write(many([]));
    await vi.waitFor(() => expect(reads).toBeGreaterThan(first));
    expect(posted).toEqual([]);
    expect(useAgentStore.getState().notifications).toEqual([]);

    write(many([recipients("fresh", "builder", ["developer"])]));
    await vi.waitFor(() => expect(posted).toHaveLength(1));
    expect(posted[0]).toMatchObject({
      title: ADDED_HEADING,
      body: "Card 7",
      target: { kind: "question", questionId: "hylla.work@main/card/k7" },
    });
    expect(useAgentStore.getState().notifications).toHaveLength(1);
    const after = reads;
    write(many([recipients("fresh", "builder", ["developer"])]));
    await vi.waitFor(() => expect(reads).toBeGreaterThan(after));
    expect(posted).toHaveLength(1);
  });
});

describe("a card archived and restored", () => {
  const OLD_ADD = recipients("add-old", "orchestrator", ["developer"]);
  const QUESTION: KanbanBoard["free_cards"][number]["questions"][number] = {
    id: "hylla.work@main/question/old",
    author: "builder",
    title: null,
    body: "Which name?",
    caused_by: null,
    answers: [],
  };
  const other = {
    ...board([]).free_cards[0],
    id: "hylla.work@main/card/other",
    title: "Other card",
  } as KanbanBoard["free_cards"][number];
  /** The board with or without the card, which holds these adds. */
  const shownWith = (adds: KanbanEntry[] | null): KanbanBoard => {
    const b = board([EARLIER]);
    b.free_cards =
      adds === null
        ? [other]
        : [
            {
              ...b.free_cards[0],
              updated_seq: adds.length + 2,
              questions: [QUESTION],
              history: adds,
            },
            other,
          ];
    return b;
  };
  const nextRead = async (): Promise<void> => {
    const before = reads;
    await vi.waitFor(() => expect(reads).toBeGreaterThan(before));
  };

  it("raises nothing for its old comment, add and question, then one for a fresh add", async () => {
    write(shownWith([OLD_ADD]));
    render(
      <NoticesBridge
        tabs={[]}
        activeId={1}
        activeSpaceId="default"
        onActivate={vi.fn()}
        onShowTab={vi.fn()}
        loadBoard={loadNoticeBoard}
      />,
    );
    await vi.waitFor(() => expect(reads).toBeGreaterThan(0));
    // Archived: a read without it.
    write(shownWith(null));
    await nextRead();
    // Restored: the same comment, add and question come back.
    write(shownWith([OLD_ADD]));
    await nextRead();
    // One more read starts only once the restore's read is handled.
    write(shownWith([OLD_ADD]));
    await nextRead();
    expect(posted).toEqual([]);
    expect(useAgentStore.getState().notifications).toEqual([]);

    const FRESH = recipients("add-fresh", "builder", ["developer"]);
    write(shownWith([OLD_ADD, FRESH]));
    await vi.waitFor(() => expect(posted).toHaveLength(1));
    expect(posted[0]).toMatchObject({ title: ADDED_HEADING, body: CARD });
    write(shownWith([OLD_ADD, FRESH]));
    await nextRead();
    expect(posted).toHaveLength(1);
    expect(useAgentStore.getState().notifications).toHaveLength(1);
  });
});
