/**
 * A terminal's declared launch command: typed into a new shell when a restart
 * restores the terminal, so a multiplexer session the user names comes back.
 * Hylla names no multiplexer; the command is whatever the user declared.
 */

// A control byte typed into a shell is a keystroke, not text: a newline would
// run a second command the field never showed.
const CONTROL = /[\x00-\x1f\x7f]/;

export class LaunchCommandRefused extends Error {}

/**
 * The command to store, or undefined for none. Refuses anything a single line
 * of plain text cannot hold, so what runs is exactly what the field showed.
 */
export function checkLaunchCommand(raw: string): string | undefined {
  const cmd = raw.trim();
  if (cmd === "") return undefined;
  if (CONTROL.test(cmd)) {
    throw new LaunchCommandRefused("Use one line of plain text.");
  }
  return cmd;
}

/** Why a stored command may not run, or null when it may. */
export function launchCommandFault(stored: unknown): string | null {
  if (typeof stored !== "string") return "it is not text";
  if (stored.trim() === "") return "it is empty";
  if (CONTROL.test(stored)) return "it holds a control character";
  return null;
}
