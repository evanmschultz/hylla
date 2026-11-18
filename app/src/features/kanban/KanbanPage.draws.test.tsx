// @vitest-environment jsdom

import { TEST_BOARD_SYNC } from "@/lib/boardSync.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanBoard, KanbanEntry, KanbanFreeCard } from "@/lib/hylla";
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
import { Profiler } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CardText } from "./CardText";
import { desktop } from "./desktop.test-support";
import KanbanPage from "./KanbanPage";
import { openPinnedBox } from "./pinnedBox.test-support";

/**
 * What one ordinary event costs the page with a card open: the commits, and
 * how many times each named component drew. The numbers are printed, and
 * each test bounds the draws that event must not cost: a thread row draws
 * only when what it shows changed.
 */

const POLL = TEST_BOARD_SYNC.mark_poll_ms;

/**
 * Counts the function components React drew in each commit, by name, through
 * the DevTools hook React reads when react-dom loads; so it is set first. A
 * fiber drew in a commit when it is not the fiber object the last commit of
 * its root held (React swaps a fiber for its alternate only when it visits
 * it) and React marked it PerformedWork (a visit that bailed out does not).
 * A call that React threw away for state it already had is not counted.
 */
const drawn = vi.hoisted(() => {
  const FUNCTION_FIBERS = new Set([0, 1, 11, 15]);
  const PERFORMED_WORK = 1;
  type Fiber = {
    tag: number;
    flags: number;
    type: unknown;
    child: Fiber | null;
    sibling: Fiber | null;
  };
  const state = {
    on: false,
    commits: 0,
    by: new Map<string, number>(),
  };
  const last = new WeakMap<object, WeakSet<Fiber>>();
  const nameOf = (type: unknown): string => {
    const t = type as {
      displayName?: string;
      name?: string;
      render?: { name?: string };
    } | null;
    return t?.displayName || t?.name || t?.render?.name || "(anonymous)";
  };
  Object.assign(globalThis, {
    __REACT_DEVTOOLS_GLOBAL_HOOK__: {
      supportsFiber: true,
      renderers: new Map(),
      inject: () => 1,
      checkDCE: () => {},
      onScheduleFiberRoot: () => {},
      onCommitFiberUnmount: () => {},
      onPostCommitFiberRoot: () => {},
      onCommitFiberRoot: (_id: number, root: { current: Fiber }) => {
        const before = last.get(root);
        const now = new WeakSet<Fiber>();
        const stack: Fiber[] = [root.current];
        while (stack.length > 0) {
          const f = stack.pop() as Fiber;
          now.add(f);
          if (
            state.on &&
            FUNCTION_FIBERS.has(f.tag) &&
            !before?.has(f) &&
            (f.flags & PERFORMED_WORK) !== 0
          ) {
            const name = nameOf(f.type);
            state.by.set(name, (state.by.get(name) ?? 0) + 1);
          }
          if (f.sibling) stack.push(f.sibling);
          if (f.child) stack.push(f.child);
        }
        last.set(root, now);
        if (state.on) state.commits += 1;
      },
    },
  });
  return state;
});

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => {
  stubDraftStorage();
  vi.useFakeTimers({ shouldAdvanceTime: true });
});
afterEach(() => {
  vi.useRealTimers();
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

const CARD = "hylla.work@main/card/k1";
const COMMENTS = 30;
/** What the board now holds for comment `n` beside what it was written as. */
const changes = new Map<number, Partial<KanbanEntry>>();
beforeEach(() => changes.clear());

function comment(n: number): KanbanEntry {
  return {
    id: `hylla.work@main/comment/c${n}`,
    author: n % 2 === 0 ? "lead" : "developer",
    // Some plain, some with Markdown, as a real thread is.
    body:
      n % 3 === 0
        ? `Comment ${n}: **done** with \`step ${n}\`.\n\n- one\n- two`
        : `Comment ${n}: plain words about the work.`,
    to: ["developer"],
    sent_at: new Date(Date.UTC(2026, 10, 1, 9, n)).toISOString(),
  };
}

function card(comments: number): KanbanFreeCard {
  return {
    id: CARD,
    title: "Release name",
    column: "waiting_on_human",
    branch: null,
    body: "The next build needs a name.",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 2,
    comments: Array.from({ length: comments }, (_, i) => ({
      ...comment(i + 1),
      ...changes.get(i + 1),
    })),
    questions: [
      {
        id: "hylla.work@main/question/k1-q1",
        author: "orchestrator",
        title: "Which name?",
        body: "Fjord or Lagom.",
        caused_by: null,
        answers: [],
      },
      {
        id: "hylla.work@main/question/k1-q2",
        author: "orchestrator",
        title: "Ship on Friday?",
        body: "The build is green.",
        caused_by: null,
        answers: [
          {
            id: "hylla.work@main/answer/k1-q2-a1",
            author: "developer",
            body: "Yes.",
          },
        ],
      },
    ],
    outcomes: [],
  };
}

/**
 * The page with the card open on a thread of `COMMENTS` comments. With
 * `holdable`, a card read can be held, as one over the real desktop takes
 * time; otherwise it lands in the same turn as the board read that asked it.
 */
async function openOnThread({ holdable = false } = {}) {
  let comments = COMMENTS;
  const board = (): KanbanBoard => ({
    columns: [{ name: "waiting_on_human", position: 0 }],
    runs: [],
    cards: [],
    free_cards: [card(comments)],
    person: "developer",
    recipients_default: ["lead"],
  });
  let held: Promise<void> | null = null;
  const d = desktop({
    hylla_kanban_board: () => board(),
    ...(holdable
      ? {
          hylla_kanban_card: async ({ cardId }) => {
            await held;
            return {
              card: null,
              free_card: board().free_cards.find((c) => c.id === cardId),
            };
          },
        }
      : {}),
  });
  render(
    <Profiler id="board" onRender={() => (profiled.commits += 1)}>
      <KanbanPage client={d.client} />
    </Profiler>,
  );
  fireEvent.click(
    await screen.findByRole("button", { name: /^Open Release name/ }),
  );
  const body = await screen.findByTestId("kanban-card-body");
  const thread = await within(body).findByTestId("kanban-thread");
  expect(thread.querySelectorAll("li[data-entry-id]").length).toBe(COMMENTS);
  // With a question open, the pinned box opens on its reply.
  openPinnedBox();
  await screen.findByTestId("kanban-answer-form");
  // Let everything the opening started settle.
  await act(() => vi.advanceTimersByTimeAsync(POLL * 3));
  return {
    body,
    /** The board and card reads asked of the desktop so far. */
    reads: () => ({
      board: d.calls("hylla_kanban_board_since").length,
      card: d.calls("hylla_kanban_card").length,
      draftSaves: d.calls("hylla_draft_save").length,
    }),
    another: () => {
      comments += 1;
      d.wrote();
    },
    /** Holds every card read until the returned call lets them answer. */
    holdCardReads: () => {
      let release = () => {};
      held = new Promise<void>((r) => {
        release = r;
      });
      return () => {
        held = null;
        release();
      };
    },
    /** The board now holds comment `n` with `change` in it. */
    changed: (n: number, change: Partial<KanbanEntry>) => {
      changes.set(n, change);
      d.wrote();
    },
  };
}

/**
 * Unfolds comment `n`, which the card opened folded: a folded comment draws
 * only its first line and its files.
 */
function unfold(body: HTMLElement, n: number): void {
  const row = body.querySelector<HTMLElement>(
    `li[data-entry-id="hylla.work@main/comment/c${n}"]`,
  );
  if (row === null) throw new Error(`no comment ${n}`);
  fireEvent.click(
    within(row).getByRole("button", { name: /^Show comment by / }),
  );
}

const profiled = { commits: 0 };

type Reads = Record<string, number>;

/**
 * What `run` drew: commits and draws by component, the busiest first, and
 * the desktop calls `reads` counts that it made.
 */
async function measure(reads: () => Reads, run: () => Promise<unknown>) {
  const before = reads();
  drawn.by.clear();
  drawn.commits = 0;
  profiled.commits = 0;
  drawn.on = true;
  await run();
  drawn.on = false;
  const after = reads();
  const by = Object.fromEntries(
    [...drawn.by.entries()].sort((a, b) => b[1] - a[1]),
  );
  return {
    commits: drawn.commits,
    profilerCommits: profiled.commits,
    calls: Object.fromEntries(
      Object.keys(after).map((k) => [k, after[k] - (before[k] ?? 0)]),
    ),
    total: [...drawn.by.values()].reduce((a, b) => a + b, 0),
    named: Object.fromEntries(
      WATCHED.map((name) => [name, drawn.by.get(name) ?? 0]),
    ),
    by,
  };
}

/** The components whose draws are the question. */
const WATCHED = [
  "KanbanPage",
  "KanbanCardDetail",
  "CardHost",
  "CommentForm",
  "AnswerForm",
  "Composer",
  "QuestionItem",
  "Section",
  "Entry",
  "EntryHead",
  "CardText",
  "MarkdownText",
  "Streamdown",
  "WrittenTime",
  "EntryDetails",
  "DeliveryLine",
  "LinkRow",
  "KanbanBoardView",
];

const report = (what: string, numbers: unknown) =>
  process.stdout.write(`[draws] ${what} ${JSON.stringify(numbers)}\n`);

describe("KanbanPage draws with a card open on a 30-comment thread", () => {
  it("says whether the React Compiler ran on this test's modules", () => {
    // A compiled function reads its memo cache as `$[n]`.
    const compiled = (fn: unknown) => /\$\[\d+\]/.test(String(fn));
    report("compiler", {
      // `memo` holds the component as its `type`.
      CardText: compiled((CardText as unknown as { type: unknown }).type),
      KanbanPage: compiled(KanbanPage),
    });
  });

  it("one poll that finds nothing new", async () => {
    const { reads } = await openOnThread();
    const numbers = await measure(reads, () =>
      act(() => vi.advanceTimersByTimeAsync(POLL)),
    );
    report("idle poll", numbers);
    expect(numbers.commits).toBe(0);
  }, 30_000);

  it("one poll that brings one new comment", async () => {
    const { body, another, reads } = await openOnThread();
    const numbers = await measure(reads, async () => {
      another();
      await act(() => vi.advanceTimersByTimeAsync(POLL));
      await waitFor(() =>
        expect(
          within(body)
            .getByTestId("kanban-thread")
            .querySelectorAll("li[data-entry-id]").length,
        ).toBe(COMMENTS + 1),
      );
      await act(async () => {});
    });
    report("new comment", numbers);
    expect(numbers.commits).toBeGreaterThan(0);
    // The new row draws, and at most one other; the old rows keep theirs.
    expect(numbers.named.Entry).toBeLessThanOrEqual(2);
    expect(numbers.named.MarkdownText).toBeLessThanOrEqual(1);
    // What each old row holds draws no more than its row does.
    for (const name of ["CardText", "EntryDetails", "DeliveryLine", "LinkRow"])
      expect(numbers.named[name], name).toBeLessThanOrEqual(2);
  }, 30_000);

  // In the case above the card read lands in the same turn as the board read,
  // so the stale thread is never drawn. Here, as in a browser, the board read
  // draws the open card stale first, then its read brings the new comment.
  it("one poll that marks the thread stale, then its read brings one new comment", async () => {
    const { body, another, holdCardReads, reads } = await openOnThread({
      holdable: true,
    });
    const stale = () => screen.queryByTestId("kanban-thread-stale");
    const respond = () =>
      within(body).getAllByRole("button", { name: "Respond to lead" })[0];
    const rows = () =>
      within(body)
        .getByTestId("kanban-thread")
        .querySelectorAll("li[data-entry-id]").length;
    const numbers = await measure(reads, async () => {
      const release = holdCardReads();
      another();
      await act(() => vi.advanceTimersByTimeAsync(POLL));
      // Stale, a Respond is said to be unavailable.
      await waitFor(() => expect(stale()).not.toBeNull());
      expect(respond().getAttribute("aria-disabled")).toBe("true");
      expect(rows()).toBe(COMMENTS);
      await act(async () => release());
      await waitFor(() => expect(rows()).toBe(COMMENTS + 1));
      await waitFor(() => expect(stale()).toBeNull());
      await act(async () => {});
    });
    report("stale then new comment", numbers);
    expect(respond().getAttribute("aria-disabled")).toBeNull();
    // The new row draws, and at most one other; the old rows keep theirs.
    // Only their Respond buttons draw, once as the thread goes stale and once
    // as it is current again: that is what says so to a screen reader.
    expect(numbers.named.Entry).toBeLessThanOrEqual(2);
    expect(numbers.by.RespondButtons).toBeLessThanOrEqual(2 * COMMENTS);
  }, 30_000);

  // A row kept from the last read must never show what the board no longer
  // holds: a comment that changed draws once, with what it is now.
  it("one poll that brings new words in an old comment", async () => {
    const { body, changed, reads } = await openOnThread();
    unfold(body, 4);
    const numbers = await measure(reads, async () => {
      changed(4, { body: "Comment 4: other words now." });
      await act(() => vi.advanceTimersByTimeAsync(POLL));
      await within(body).findByText("Comment 4: other words now.");
      await act(async () => {});
    });
    report("changed comment", numbers);
    expect(within(body).queryByText(/Comment 4: plain words/)).toBeNull();
    expect(numbers.named.Entry).toBe(1);
  }, 30_000);

  it("one poll that brings a new receipt on an old comment", async () => {
    const { body, changed, reads } = await openOnThread();
    const row = () =>
      body.querySelector('li[data-entry-id="hylla.work@main/comment/c4"]');
    unfold(body, 4);
    const before = row()?.textContent;
    const numbers = await measure(reads, async () => {
      changed(4, {
        receipts: [
          { to: "developer", stage: "received", at: "2026-11-01T10:00:00Z" },
        ],
      });
      await act(() => vi.advanceTimersByTimeAsync(POLL));
      await waitFor(() => expect(row()?.textContent).not.toBe(before));
      await act(async () => {});
    });
    report("new receipt", numbers);
    expect(numbers.named.Entry).toBe(1);
    // The row's delivery line says what the receipt added.
    const delivery = within(row() as HTMLElement).getByTestId("delivery");
    expect(
      delivery.querySelector('[data-delivery-state="received"]')?.textContent,
    ).toMatch(/^Received by developer/);
    expect(
      delivery.querySelector('[data-delivery-state="pending"]'),
    ).toBeNull();
  }, 30_000);

  /** One key typed in `box`, then what follows it: its draft saved, then the polls that see it. */
  async function oneKey(
    what: string,
    box: HTMLTextAreaElement,
    reads: () => Reads,
  ) {
    const key = await measure(reads, async () => {
      await act(async () => {
        fireEvent.keyDown(box, { key: "F" });
        fireEvent.change(box, { target: { value: "F" } });
        fireEvent.keyUp(box, { key: "F" });
      });
    });
    report(`key in ${what}`, key);
    const after = await measure(reads, () =>
      act(() => vi.advanceTimersByTimeAsync(POLL * 2)),
    );
    report(`after key in ${what} (draft save + 2 polls)`, after);
    expect(box.value).toBe("F");
    // A key redraws no thread row: the box holds what is typed.
    expect(key.named.Entry).toBe(0);
    // The draft save moves the board's mark and the card is read again, but
    // nothing in the thread changed, so no row draws again.
    expect(after.calls.draftSaves).toBeGreaterThan(0);
    expect({
      Entry: after.named.Entry,
      CardText: after.named.CardText,
      MarkdownText: after.named.MarkdownText,
      EntryDetails: after.named.EntryDetails,
      DeliveryLine: after.named.DeliveryLine,
      LinkRow: after.named.LinkRow,
    }).toEqual({
      Entry: 0,
      CardText: 0,
      MarkdownText: 0,
      EntryDetails: 0,
      DeliveryLine: 0,
      LinkRow: 0,
    });
  }

  it("one key typed in the reply box of the open question", async () => {
    const { reads } = await openOnThread();
    const form = screen.getByTestId("kanban-answer-form");
    await oneKey(
      "reply box",
      within(form).getByRole("textbox") as HTMLTextAreaElement,
      reads,
    );
  }, 30_000);

  it("one key typed in the comment box", async () => {
    const { body, reads } = await openOnThread();
    // Respond on a comment puts the pinned box on a comment.
    fireEvent.click(
      within(body).getAllByRole("button", { name: "Respond to lead" })[0],
    );
    const form = await screen.findByTestId("kanban-comment-form");
    await act(() => vi.advanceTimersByTimeAsync(POLL * 3));
    await oneKey(
      "comment box",
      within(form).getByRole("textbox") as HTMLTextAreaElement,
      reads,
    );
  }, 30_000);
});
