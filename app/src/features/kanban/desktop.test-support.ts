import { wholeChanges } from "@/lib/boardSync.test-support";
import {
  createHyllaClient,
  type HyllaClient,
  type KanbanBoard,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { DraftBoard, draftsStamp } from "./boardDraft.test-support";
import { answering } from "./boardSearch.test-support";

/** One desktop command's answer: what the Rust side returns, or throws. */
export type Answer = (args: Record<string, unknown>) => unknown;

/** A test's desktop: Hylla's own client on it, and what the page sent it. */
export interface TestDesktop {
  client: HyllaClient;
  /** The arguments of every call to `cmd`, oldest first. */
  calls: (cmd: string) => Record<string, unknown>[];
  /**
   * Moves the board mark, as a write by another device or an agent does: a
   * test that changes what its board answers says so here.
   */
  wrote: () => void;
}

/**
 * The desktop behind Hylla's own client, at the true boundary: Tauri's IPC
 * mock answers each command, so the page, its hooks and the client run for
 * real. The board mark moves only when the board was written, as the
 * desktop's does: a write through it, a draft written in its store, or one
 * the test makes as another device would (`wrote`), never on a poll alone.
 * The workflow
 * feed is empty, the board search offers keyword alone and finds nothing,
 * and the person's drafts are kept as the desktop keeps them, unless the
 * test answers them. A command the test did not answer
 * is refused, so a page that starts asking for something new fails loud.
 * With `events`, Tauri's own event mock carries the app's events, such as a
 * file dropped on the window.
 */
export function desktop(
  answers: Record<string, Answer>,
  { events = false }: { events?: boolean } = {},
): TestDesktop {
  const sent: { cmd: string; args: Record<string, unknown> }[] = [];
  // Writes through this desktop, and those the test makes as another
  // device or an agent would (`wrote`).
  let writes = 0;
  let mark = 0;
  let last: string | null = null;
  const all: Record<string, Answer> = {
    // The person's drafts, kept as the desktop keeps them, empty at first.
    ...new DraftBoard().answers(),
    // A poll that finds nothing written since leaves the mark where it was,
    // so a wrong read is never put right by a later poll no write caused.
    // The drafts are read from their store, so another device's draft write
    // moves it too; the test's own answers are never called for it, since
    // some count their calls.
    hylla_kanban_board_mark: () => {
      const now = JSON.stringify([
        writes,
        draftsStamp(all.hylla_draft_get)?.(),
      ]);
      if (now !== last) {
        last = now;
        mark += 1;
      }
      return { mark: String(mark) };
    },
    hylla_workflow_events: () => ({ items: [], truncated: false }),
    hylla_board_search: answering(),
    hylla_board_sync_settings: () => ({
      mark_poll_ms: 1000,
      archived_page_bytes: 262144,
      comment_timeout_ms: 60_000,
    }),
    ...answers,
  };
  // The board a test answers whole is the board its reader keeps up with:
  // every ask answered whole, so the reader holds exactly that board.
  const whole = all.hylla_kanban_board;
  if (all.hylla_kanban_board_since === undefined && whole !== undefined) {
    all.hylla_kanban_board_since = async (args) =>
      wholeChanges((await whole(args)) as KanbanBoard);
  }
  // The declared columns are the board's own, with no card order, as the
  // desktop reads them from settings alone.
  if (all.hylla_board_columns === undefined && whole !== undefined) {
    all.hylla_board_columns = async (args) =>
      ((await whole(args)) as KanbanBoard).columns.map((column) => ({
        ...column,
        order: [],
      }));
  }
  // A card opened reads whole from the board the test answers. One that left
  // it reads as the desktop reads an archived card: as it was, flagged.
  if (all.hylla_kanban_card === undefined && whole !== undefined) {
    const seen = new Map<unknown, KanbanFreeCard>();
    all.hylla_kanban_card = async (args) => {
      const board = (await whole(args)) as KanbanBoard;
      const id = args.cardId;
      const free = board.free_cards.find((c) => c.id === id);
      if (free !== undefined) seen.set(id, free);
      const left = seen.get(id);
      return {
        card: board.cards.find((c) => c.id === id) ?? null,
        free_card:
          free ?? (left === undefined ? null : { ...left, archived: true }),
      };
    };
  }
  mockWindows("main");
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      sent.push({ cmd, args });
      const answer = all[cmd];
      if (answer === undefined) throw `the test's desktop has no ${cmd}`;
      if (BOARD_WRITES.test(cmd)) writes += 1;
      return answer(args);
    },
    { shouldMockEvents: events },
  );
  return {
    client: createHyllaClient({ transport: { kind: "tauri" } }),
    calls: (cmd) => sent.filter((s) => s.cmd === cmd).map((s) => s.args),
    wrote: () => {
      writes += 1;
    },
  };
}

/**
 * The commands that write what a board read returns: the cards and their
 * threads, and the board's own settings. A draft's save or removal is not
 * among them: one refused writes nothing, and the draft store says itself
 * whether it changed.
 */
const BOARD_WRITES =
  /^hylla_(card_(?!history$)[a-z_]+|board_(column|tag|session_remove|sub_cards|archived_lane|sessions_set))$/;

/** The desktop's side of a reply: what `hylla_card_answer` returns or throws. */
export type AnswerDesk = (
  cardId: string,
  questionId: string,
  text: string,
  to: string[],
  attachments?: string[],
) => unknown;

/** The desktop's side of a delete: what `hylla_card_delete` returns or throws. */
export type DeleteDesk = (
  cardId: string,
  version: string,
  thread: string[],
) => unknown;

/**
 * A desktop whose reply and delete commands are `answer` and `remove`, each
 * handed what the client sent, field by field; `more` answers other commands.
 */
export function replyDesktop(
  answer: AnswerDesk,
  remove: DeleteDesk = () => undefined,
  more: Record<string, Answer> = {},
): TestDesktop {
  return desktop({
    ...more,
    hylla_card_answer: ({ request }) => {
      const r = request as {
        card_id: string;
        question_id: string;
        text: string;
        to: string[];
        attachments?: string[];
      };
      return r.attachments === undefined
        ? answer(r.card_id, r.question_id, r.text, r.to)
        : answer(r.card_id, r.question_id, r.text, r.to, r.attachments);
    },
    hylla_card_delete: ({ request }) => {
      const r = request as {
        card_id: string;
        card_version: string;
        thread: string[];
      };
      return remove(r.card_id, r.card_version, r.thread);
    },
  });
}
