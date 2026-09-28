/**
 * How the desktop words a terminal it no longer has, as a phone's write,
 * resize or close is answered; `gone` in `src-tauri/src/modules/pty/mod.rs`
 * must lead with it. Ids never repeat, so the terminal is not coming back.
 */
export const PTY_GONE = "pty-gone:";

/** The desktop answered that this terminal is gone, as opposed to failing. */
export function isPtyGone(e: unknown): boolean {
  return typeof e === "string" && e.startsWith(PTY_GONE);
}
