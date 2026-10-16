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

/**
 * How the desktop words a phone's own-terminal call on a terminal that is a
 * desktop terminal now, as one this phone opened is after the desktop
 * restarts; `PTY_ON_DESKTOP` in `src-tauri/src/modules/pty/mod.rs` must match.
 * The terminal still runs, and the phone reaches it from Terminals.
 */
export const PTY_ON_DESKTOP = "pty-on-desktop:";

/** The desktop answered that this terminal is one of its own tabs now. */
export function isPtyOnDesktop(e: unknown): boolean {
  return typeof e === "string" && e.startsWith(PTY_ON_DESKTOP);
}
