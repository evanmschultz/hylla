export type TerminalKeyEvent = Pick<
  KeyboardEvent,
  "altKey" | "ctrlKey" | "metaKey" | "key" | "code"
>;

export type PlatformOpts = { isMac: boolean };

/** Home and End as terminfo's `khome`/`kend` for xterm name them. Stock macOS
 * zsh binds exactly these, in its emacs and its vi keymap alike, and ignores
 * the `CSI H`/`CSI F` form xterm.js sends outside application-cursor mode.
 * bash, vim, less and Claude Code read them too, which Ctrl+A and Ctrl+E
 * cannot claim: vi-mode zsh types those as text and vim increments a number. */
const HOME = "\x1bOH";
const END = "\x1bOF";
/** kill-line: to the end of the line. */
const KILL_TO_END = "\x0b";
/** Ctrl+U alone clears the whole line only in emacs-mode zsh; bash, vi-mode
 * zsh and Claude Code clear back to the line start. From the end of the line
 * both meanings clear all of it. */
const KILL_WHOLE_LINE = `${END}\x15`;
const KILL_WORD_BACK = "\x17";
const KILL_WORD_FORWARD = "\x1bd";

function isKey(event: TerminalKeyEvent, name: string): boolean {
  return event.key === name || event.code === name;
}

const onlyMeta = (e: TerminalKeyEvent) => e.metaKey && !e.altKey && !e.ctrlKey;
const onlyAlt = (e: TerminalKeyEvent) => e.altKey && !e.metaKey && !e.ctrlKey;
const onlyCtrl = (e: TerminalKeyEvent) => e.ctrlKey && !e.altKey && !e.metaKey;
const bare = (e: TerminalKeyEvent) => !e.ctrlKey && !e.altKey && !e.metaKey;

export function terminalWordNavigationSequence(
  event: TerminalKeyEvent,
): string | null {
  if (!onlyAlt(event)) return null;
  if (isKey(event, "ArrowLeft")) return "\x1bb";
  if (isKey(event, "ArrowRight")) return "\x1bf";
  return null;
}

/** Cmd+Left/Right → line start / line end.
 * macOS-only — Cmd doesn't exist as a navigation modifier elsewhere. */
export function terminalLineNavigationSequence(
  event: TerminalKeyEvent,
  opts: PlatformOpts,
): string | null {
  if (!opts.isMac || !onlyMeta(event)) return null;
  if (isKey(event, "ArrowLeft")) return HOME;
  if (isKey(event, "ArrowRight")) return END;
  return null;
}

/** Home/End (Fn+Left/Right on a Mac laptop) → line start / line end.
 * macOS-only: elsewhere the shells bind the form xterm.js already sends. */
export function terminalHomeEndSequence(
  event: TerminalKeyEvent,
  opts: PlatformOpts,
): string | null {
  if (!opts.isMac || !bare(event)) return null;
  if (isKey(event, "Home")) return HOME;
  if (isKey(event, "End")) return END;
  return null;
}

/** Modifier+Backspace (delete back) and Modifier+Delete (delete forward):
 *   macOS  Cmd+Backspace    → the whole line
 *   macOS  Option+Backspace → the word behind
 *   macOS  Cmd+Delete       → to the end of the line
 *   macOS  Option+Delete    → the word ahead
 *   Other  Ctrl+Backspace   → the word behind
 * Plain Delete, and Ctrl+Delete off macOS, already arrive as sequences the
 * shells bind, so they are left to xterm.js.
 */
export function terminalDeleteSequence(
  event: TerminalKeyEvent,
  opts: PlatformOpts,
): string | null {
  if (isKey(event, "Backspace")) {
    if (opts.isMac) {
      if (onlyMeta(event)) return KILL_WHOLE_LINE;
      if (onlyAlt(event)) return KILL_WORD_BACK;
      return null;
    }
    return onlyCtrl(event) ? KILL_WORD_BACK : null;
  }
  if (isKey(event, "Delete") && opts.isMac) {
    if (onlyMeta(event)) return KILL_TO_END;
    if (onlyAlt(event)) return KILL_WORD_FORWARD;
  }
  return null;
}

/** The chords no program can read for itself, sent whatever is on screen.
 * A Cmd chord has no terminal encoding: xterm.js sends Cmd+Backspace as a
 * plain Backspace. Option+Delete has one, `CSI 3;3~`, but Claude Code reads
 * it as delete-to-end-of-line and the shells type it as text. */
function terminalUnreadableChord(
  event: TerminalKeyEvent,
  opts: PlatformOpts,
): string | null {
  if (!opts.isMac) return null;
  if (onlyMeta(event))
    return (
      terminalLineNavigationSequence(event, opts) ??
      terminalDeleteSequence(event, opts)
    );
  if (onlyAlt(event) && isKey(event, "Delete"))
    return terminalDeleteSequence(event, opts);
  return null;
}

/** Rewrite for a shell prompt. A TUI on the alternate screen (vim, less,
 * Claude Code) reads the keys with a usable native encoding itself, so it
 * gets only the chords that have none. */
export function terminalShellRewrite(
  event: TerminalKeyEvent,
  opts: PlatformOpts & { altScreen: boolean },
): string | null {
  const command = terminalUnreadableChord(event, opts);
  if (command || opts.altScreen) return command;
  return (
    terminalWordNavigationSequence(event) ??
    terminalHomeEndSequence(event, opts) ??
    terminalDeleteSequence(event, opts)
  );
}
