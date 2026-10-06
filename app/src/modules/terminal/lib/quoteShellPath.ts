import { IS_WINDOWS } from "@/lib/platform";

// A clean path stays verbatim: Claude Code resolves an image path to
// "[Image #N]" only when it can read the path back.
const SAFE_WINDOWS = /^[A-Za-z0-9_@%+=:,./\\-]+$/;
// Every printable ASCII character a shell could read as syntax.
const SHELL_SPECIAL = /[^A-Za-z0-9_@%+=:,./\-\u0080-\u{10FFFF}]/gu;
// A backslash before a newline joins lines instead of keeping the newline.
const CONTROL = /[\u0000-\u001f\u007f]/;

/**
 * One path as a shell word. Special characters are backslash-escaped, as
 * Terminal.app and iTerm2 do when a file is dropped: Claude Code splits a
 * paste of several paths at each " /" and un-escapes backslashes, so it reads
 * every escaped path back, where a quoted one keeps its quotes.
 */
export function quoteShellPath(p: string): string {
  if (IS_WINDOWS) {
    return SAFE_WINDOWS.test(p) ? p : `"${p.replace(/"/g, '""')}"`;
  }
  if (CONTROL.test(p)) return `'${p.replace(/'/g, `'\\''`)}'`;
  return p.replace(SHELL_SPECIAL, (c) => `\\${c}`);
}

export function formatDroppedPaths(paths: string[]): string {
  return `${paths.map(quoteShellPath).join(" ")} `;
}
