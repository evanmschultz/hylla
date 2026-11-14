/**
 * The desktop calls the phone sends quiet: the native link sends a cover beat
 * after each frame to hide typing rhythm, and a quiet frame does not lengthen
 * it. A call left off this list only costs speed; a call put on it wrongly
 * shows when the person typed. So only a call no key press ever causes is
 * here, each with the reason.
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
