/**
 * The DEMO page's desktop: Tauri's own IPC mock answers every command the
 * real components send, from the synthetic fixture alone. Nothing reaches a
 * backend, a disk or a shell. A command the fixture does not know is answered
 * with nothing and recorded, so the capture can name every gap it ran into;
 * if it would have changed something, the person is told it did not. Nothing
 * here rejects, since a rejection nobody catches stays on the page as an alert.
 */

import { boardDigest } from "@/lib/boardSync";
import type { KanbanBoard, KanbanBoardChanges } from "@/lib/hylla";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { boardOf, branchAt, changedOf, filesOf, projectOf } from "./fixture";
import { readThemeMode, writeThemeMode } from "./kept";
import { raiseNotice } from "./notice";

let selection = "";
let links: Record<string, boolean> = {};

/** The branch the page shows; every project-owned answer follows it. */
export function showSelection(branchId: string): void {
  selection = branchId;
}

/** Which projects allow links; the mobile board's answers follow it. */
export function showLinks(allowed: Record<string, boolean>): void {
  links = allowed;
}

function project() {
  return projectOf(selection);
}

function linksOn(): boolean {
  return links[project().id] === true;
}

function boardNow(): KanbanBoard {
  return boardOf(project().id, linksOn());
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
  const owner = branchAt(root, selection);
  const changed = owner ? changedOf(owner) : [];
  const branch = owner?.split("@")[1] ?? "main";
  return {
    repoRoot: root,
    branch,
    upstream: `origin/${branch}`,
    // Nothing to push or pull: a press there would end in the panel's own
    // "Pushed to ...", and nothing was.
    ahead: 0,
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
  // The theme mode alone is kept, so it outlives the frame; no other setting
  // has a control on this page.
  hylla_app_store_entries: (args) => {
    const mode = args.store === "settings" ? readThemeMode() : null;
    return mode ? [["theme", mode]] : [];
  },
  hylla_app_store_get: (args) =>
    args.store === "settings" && args.key === "theme" ? readThemeMode() : null,
  hylla_app_store_set: (args) => {
    if (args.store === "settings" && args.key === "theme") {
      writeThemeMode(args.value);
    }
    return null;
  },
  hylla_app_store_delete: () => false,
  // Taken as said and forgotten: typing into a box asked for nothing to happen.
  hylla_draft_save: () => null,
  hylla_draft_clear: () => null,
  hylla_kanban_board: () => boardNow(),
  // The link setting is in the mark, so a flip reaches a board already drawn.
  hylla_kanban_board_mark: () => ({
    mark: `${project().id}:${linksOn() ? "links" : "no-links"}`,
  }),
  hylla_kanban_board_since: () => wholeBoard(boardNow()),
  hylla_kanban_card: (args) => {
    const id = args.cardId;
    return {
      card: null,
      free_card: boardNow().free_cards.find((c) => c.id === id) ?? null,
    };
  },
  hylla_board_sync_settings: () => ({
    mark_poll_ms: 1000,
    archived_page_bytes: 262144,
    comment_timeout_ms: 60_000,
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
    filesOf(selection, String(args.path)).map((e) => ({
      name: e.name,
      kind: e.kind,
      size: 1024,
      mtime: 0,
      gitignored: false,
      protected: false,
    })),
  fs_stat: (args) => ({
    is_dir: filesOf(selection, String(args.path)).length > 0,
  }),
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
  list_subdirs: (args) =>
    filesOf(selection, String(args.path))
      .filter((e) => e.kind === "dir")
      .map((e) => e.name),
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
  git_list_branches: () => ({
    branches: project()
      .children.filter((c) => c.kind === "branch")
      .map((c) => ({
        name: c.name,
        kind: "local",
        worktreePath: null,
        isHead: c.id === selection,
        isDetached: false,
      })),
  }),
  pty_list_shells: () => [],
  pty_sessions: () => [],
  wsl_list_distros: () => [],
  "plugin:path|resolve_directory": () => "/Users/demo",
  remote_connections: () => [],
  remote_paused: () => false,
  remote_link_fault: () => null,
  remote_pair_requests: () => [],
  // Null is the app's own "no authority" state: built-in themes stand, and a
  // partial answer would fail its decoder and draw an alert.
  theme_authority_snapshot: () => null,
  // The board's own sub-cards switch is pressed in plain view: it says so and
  // keeps the view as it was, since a refusal would stand on the page as an alert.
  hylla_board_sub_cards: () => {
    raiseNotice("That change (hylla_board_sub_cards)");
    return { separate: boardNow().sub_cards_separate === true };
  },
};

/**
 * The commands that would change something. Asked for by name, so an unknown
 * read at boot never reads as a person's act.
 */
const WRITE =
  /^(git_(stage|unstage|discard|commit|fetch|pull_ff_only|push|checkout_branch)|fs_(rename|delete|copy|create_file|create_dir)|hylla_card_(?!history$)\w+|hylla_board_(column|archived_lane|sub_cards|tag|session_remove)|fs_search|open_settings_window|plugin:opener\|\w+)$|_(set|upsert|delete|save|reset|revoke)$/;

/**
 * Commands whose callers read the answer and show a failure: an empty answer
 * would read as a card made, or fail as a raw TypeError. Refused in words.
 */
const REFUSED =
  /^(hylla_card_(?!history$)\w+|hylla_board_(column|archived_lane|tag|session_remove)|fs_search)$/;

/** Commands the fixture had no answer for, in the order first asked. */
const unknown: string[] = [];

export function installDemoIpc(initial: string): void {
  showSelection(initial);
  (window as unknown as { __demoUnknown: string[] }).__demoUnknown = unknown;
  mockWindows("main");
  mockIPC(
    (cmd, payload) => {
      const answer = ANSWERS[cmd];
      if (answer) return answer((payload ?? {}) as Args);
      if (!unknown.includes(cmd)) unknown.push(cmd);
      if (WRITE.test(cmd)) raiseNotice(`That change (${cmd})`);
      if (REFUSED.test(cmd)) throw new Error("Not in this demo.");
      return null;
    },
    { shouldMockEvents: true },
  );
}
