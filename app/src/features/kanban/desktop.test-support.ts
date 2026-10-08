import { createHyllaClient, type HyllaClient } from "@/lib/hylla";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { answering } from "./boardSearch.test-support";

/** One desktop command's answer: what the Rust side returns, or throws. */
export type Answer = (args: Record<string, unknown>) => unknown;

/** A test's desktop: Hylla's own client on it, and what the page sent it. */
export interface TestDesktop {
  client: HyllaClient;
  /** The arguments of every call to `cmd`, oldest first. */
  calls: (cmd: string) => Record<string, unknown>[];
}

/**
 * The desktop behind Hylla's own client, at the true boundary: Tauri's IPC
 * mock answers each command, so the page, its hooks and the client run for
 * real. The board mark moves on every poll, as after a write, the workflow
 * feed is empty, and the board search offers keyword alone and finds
 * nothing, unless the test answers them. A command the test did not answer
 * is refused, so a page that starts asking for something new fails loud.
 * With `events`, Tauri's own event mock carries the app's events, such as a
 * file dropped on the window.
 */
export function desktop(
  answers: Record<string, Answer>,
  { events = false }: { events?: boolean } = {},
): TestDesktop {
  const sent: { cmd: string; args: Record<string, unknown> }[] = [];
  let mark = 0;
  const all: Record<string, Answer> = {
    hylla_kanban_board_mark: () => ({ mark: String(++mark) }),
    hylla_workflow_events: () => ({ items: [], truncated: false }),
    hylla_board_search: answering(),
    ...answers,
  };
  mockWindows("main");
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      sent.push({ cmd, args });
      const answer = all[cmd];
      if (answer === undefined) throw `the test's desktop has no ${cmd}`;
      return answer(args);
    },
    { shouldMockEvents: events },
  );
  return {
    client: createHyllaClient({ transport: { kind: "tauri" } }),
    calls: (cmd) => sent.filter((s) => s.cmd === cmd).map((s) => s.args),
  };
}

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
