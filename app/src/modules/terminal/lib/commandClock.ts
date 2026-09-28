/**
 * How long each command in a local terminal ran, from the shell's own
 * start and end marks (OSC 133 C and D, or the block terminal's mode). Anyone
 * who cares when a command ends — notices — listens here instead of parsing
 * the terminal a second time.
 */

import type { CommandMark } from "./osc-handlers";

export type FinishedCommand = {
  leafId: number;
  durationMs: number;
  /** The command line the shell reported at start, when it reported one. */
  command: string | null;
  /** The exit status the shell reported, when it reported one. */
  exitCode: number | null;
};

type Started = { at: number; command: string | null };

const running = new Map<number, Started>();
const listeners = new Set<(c: FinishedCommand) => void>();

/** A command began in `leafId`. */
export function commandStarted(
  leafId: number,
  command: string | null,
  now: number = Date.now(),
): void {
  running.set(leafId, { at: now, command });
}

/** The command in `leafId` ended; nothing happens when none was seen starting. */
export function commandEnded(
  leafId: number,
  exitCode: number | null,
  now: number = Date.now(),
): void {
  const started = running.get(leafId);
  if (!started) return;
  running.delete(leafId);
  const done: FinishedCommand = {
    leafId,
    durationMs: Math.max(0, now - started.at),
    command: started.command,
    exitCode,
  };
  for (const l of listeners) l(done);
}

/**
 * Drops a start whose end can no longer be timed: the leaf is replaying old
 * output (its marks are history, not now) or it went away.
 */
export function commandForgotten(leafId: number): void {
  running.delete(leafId);
}

/**
 * Times one shell mark in `leafId`. `skip` holds for a mirrored leaf, whose
 * commands are the desktop's to time, and while old output replays, whose
 * marks are history; a start held there is forgotten, never finished. A
 * nested start is the running command's own output and times nothing.
 */
export function clockMark(
  leafId: number,
  running: boolean,
  mark: CommandMark,
  { skip }: { skip: boolean },
  now: number = Date.now(),
): void {
  if (skip) {
    commandForgotten(leafId);
    return;
  }
  if (mark.nested) return;
  if (running) commandStarted(leafId, mark.command ?? null, now);
  else commandEnded(leafId, mark.exitCode ?? null, now);
}

export function onCommandFinished(
  listener: (c: FinishedCommand) => void,
): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
