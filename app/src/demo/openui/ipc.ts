/**
 * The DEMO page's desktop: Tauri's own IPC mock answers every command the
 * real components send, from the synthetic fixture alone. Nothing reaches a
 * backend, a disk or a shell. A command the fixture does not know is answered
 * with nothing and recorded, so the capture can name every gap it ran into.
 */

import { boardDigest } from "@/lib/boardSync";
import type { KanbanBoard, KanbanBoardChanges } from "@/lib/hylla";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { BOARDS, CHANGED, FILES, LINKED_CARD_SEEN, projectOf } from "./fixture";

let selection = "";

/** The branch the page shows; every project-owned answer follows it. */
export function showSelection(branchId: string): void {
  selection = branchId;
}

function project() {
  return projectOf(selection);
}

/** The shot opens the card whose link names a card on another project's board. */
let linkSeen = false;

function boardNow(): KanbanBoard {
  const board = BOARDS[project().id];
  if (!board) throw new Error(`DEMO: no board for ${project().id}`);
  if (!linkSeen || project().id !== "hylla-mobile") return board;
  return {
    ...board,
    columns: [...board.columns, LINKED_CARD_SEEN.column],
    free_cards: [...board.free_cards, LINKED_CARD_SEEN.card()],
  };
}

let at = 0;

/** The whole board as one change set, so the reader holds exactly it. */
function wholeBoard(board: KanbanBoard): KanbanBoardChanges {
  at += 1;
  const cards = board.free_cards.map((c) => ({
    ...c,
    touched_seq: c.touched_seq ?? c.updated_seq,
    thread_held: false,
  }));
  const orders: Record<string, string[]> = {};
  for (const column of board.columns) {
    orders[column.name] = cards
      .filter((c) => c.column === column.name)
      .sort((a, b) => (a.position ?? 0) - (b.position ?? 0))
      .map((c) => c.id);
  }
  return {
    at,
    since: 0,
    store_id: `demo-${project().id}`,
    ids_digest: boardDigest(cards.map((c) => [c.id, c.touched_seq])),
    open_count: cards.length,
    person: board.person ?? null,
    cards: [],
    free_cards: cards,
    removed: [],
    archived: [],
    archived_count: 0,
    columns: board.columns.map((c) => ({ ...c, order: [] })),
    orders,
    runs: [],
    recipients_default: board.recipients_default ?? [],
    looks: {
      archived_lane_shown: false,
      sub_cards_separate: false,
      card_kinds: [],
      entry_labels: [],
      colours: [],
    },
    people: { participants: ["developer", "orch"], sessions: [], aliases: {} },
    held: {},
  };
}

function gitStatus(root: string) {
  const changed = CHANGED[root] ?? [];
  const branch = selection.split("@")[1] ?? "main";
  return {
    repoRoot: root,
    branch,
    upstream: `origin/${branch}`,
    ahead: 1,
    behind: 0,
    isDetached: false,
    truncated: false,
    changedFiles: changed.map((path) => ({
      path,
      originalPath: null,
      indexStatus: " ",
      worktreeStatus: "M",
      staged: false,
      unstaged: true,
      untracked: false,
      statusLabel: "Modified",
    })),
  };
}

type Args = Record<string, unknown>;

const ANSWERS: Record<string, (args: Args) => unknown> = {
  hylla_app_store_entries: () => [],
  hylla_app_store_get: () => null,
  hylla_app_store_set: () => null,
  hylla_app_store_delete: () => false,
  hylla_kanban_board: () => boardNow(),
  hylla_kanban_board_mark: () => ({ mark: `${project().id}` }),
  hylla_kanban_board_since: () => wholeBoard(boardNow()),
  hylla_kanban_card: (args) => {
    const id = args.cardId;
    return {
      card: null,
      free_card: boardNow().free_cards.find((c) => c.id === id) ?? null,
    };
  },
  hylla_board_sync_settings: () => ({
    mark_poll_ms: 60_000,
    archived_page_bytes: 262144,
  }),
  hylla_workflow_events: () => ({ items: [], truncated: false }),
  hylla_draft_get: () => null,
  hylla_board_search: () => ({
    at_seq: 1,
    cards: [],
    matched: 0,
    truncated: false,
    next_cursor: null,
    modes: ["keyword"],
  }),
  fs_read_dir: (args) =>
    (FILES[String(args.path)] ?? []).map((e) => ({
      name: e.name,
      kind: e.kind,
      size: 1024,
      mtime: 0,
      gitignored: false,
      protected: false,
    })),
  fs_stat: (args) => ({ is_dir: String(args.path) in FILES }),
  fs_watch_add: (args) => ({
    outcomes: (
      (args.leaseRequests as Array<{
        requestId: string;
        leaseId: string;
        path: string;
      }>) ?? []
    ).map((r) => ({
      requestId: r.requestId,
      leaseId: r.leaseId,
      status: "accepted",
      canonical: r.path,
      message: null,
    })),
  }),
  fs_watch_remove: () => ({ outcomes: [] }),
  git_panel_snapshot: () => {
    const root = project().root;
    const status = gitStatus(root);
    return {
      repo: {
        repoRoot: root,
        branch: status.branch,
        upstream: status.upstream,
        isDetached: false,
      },
      status,
    };
  },
  git_status: (args) => gitStatus(String(args.repoRoot)),
  git_list_branches: () => ({ branches: [] }),
  pty_list_shells: () => [],
  pty_sessions: () => [],
  wsl_list_distros: () => [],
};

/** Commands the fixture had no answer for, in the order first asked. */
const unknown: string[] = [];

export function installDemoIpc(initial: string, crossLink: boolean): void {
  showSelection(initial);
  linkSeen = crossLink;
  (window as unknown as { __demoUnknown: string[] }).__demoUnknown = unknown;
  mockWindows("main");
  mockIPC(
    (cmd, payload) => {
      const answer = ANSWERS[cmd];
      if (answer) return answer((payload ?? {}) as Args);
      if (!unknown.includes(cmd)) unknown.push(cmd);
      return null;
    },
    { shouldMockEvents: true },
  );
}
