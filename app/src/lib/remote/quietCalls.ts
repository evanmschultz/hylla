/**
 * The desktop calls the phone sends marked quiet. The native link sends a
 * cover beat after an unmarked small frame to hide typing rhythm; a marked
 * frame does not start or extend it. The mark is by call, not by cause: a
 * call on this list is quiet whatever led to it, and a quiet frame queued
 * ahead of a typed one can delay that frame and its tail. A call left off the
 * list only costs speed; a call put on it wrongly shows when the person
 * typed. So the list is fixed and named, each call with the reason.
 */
export const QUIET_CALLS: ReadonlyMap<string, string> = new Map([
  [
    "hylla_kanban_board_mark",
    "the board reader's timer asks it; a link coming back or a refresh does too",
  ],
  [
    "hylla_kanban_board_since",
    "the board reader asks it only after a mark moved, or on its own refresh",
  ],
  [
    "hylla_kanban_board_graph",
    "the board's Flow layout asks it after each board read, one at a time",
  ],
  [
    "hylla_workflow_events",
    "the runs feed's timer asks it, at the desktop's declared cadence",
  ],
  [
    "pty_pause",
    "the terminal's flow control sends it when output piles up, not a key",
  ],
  [
    "pty_resume",
    "the terminal's flow control sends it when output drains, not a key",
  ],
  [
    "remote_sessions",
    "the terminals list's timer, a link check and Try again ask it",
  ],
  [
    "hylla_graph_head",
    "the graph page's timer asks it; choosing another graph does too",
  ],
]);

/** The pace a desktop call is sent at; undefined sends it as typed. */
export function paceOf(cmd: string): "quiet" | undefined {
  return QUIET_CALLS.has(cmd) ? "quiet" : undefined;
}
