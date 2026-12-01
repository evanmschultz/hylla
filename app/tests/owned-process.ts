import {
  type ChildProcess,
  type SpawnOptions,
  spawn,
} from "node:child_process";
import path from "node:path";
import type { Readable } from "node:stream";
import { FixtureBoundExpired } from "./fixture-bound";

export const OWNED_PROCESS_STOP_BOUND_MS = 5_000;
/**
 * TERM wait for a nested Playwright run: its own teardown stops the web servers
 * and browsers it started in sessions of their own, which the wrapper's KILL
 * cannot reach.
 */
export const NESTED_PLAYWRIGHT_STOP_WAIT_MS = 15_000;
/** The wrapper's own TERM wait when `spawnOwned` names none. */
const OWNED_CHILD_DEFAULT_STOP_WAIT_MS = 3_000;
/** Time past the TERM wait for the KILL and the pipes to close. */
const STOP_MARGIN_MS = 2_000;
/**
 * The longest TERM wait: Node runs a timer longer than 2147483647 ms after
 * 1 ms, and the stop bound adds the margin to the wait.
 */
const MAX_STOP_WAIT_MS = 2_147_483_647 - STOP_MARGIN_MS;

/** The wrapper's exit when it started nothing: no stop pipe, or no group of its own. */
export const OWNED_CHILD_SETUP_FAILED = 70;
/** The wrapper's exit when its command could not be started. */
export const OWNED_CHILD_START_FAILED = 71;

const OWNED_CHILD = path.join(import.meta.dirname, "owned-child.mjs");

/** A stuck owner must report failure instead of holding the runner forever. */
export async function withinBound<T>(
  operation: Promise<T>,
  ms: number,
  label: string,
): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      operation,
      new Promise<never>((_, reject) => {
        timer = setTimeout(
          () => reject(new FixtureBoundExpired(`${label} exceeded ${ms}ms`)),
          ms,
        );
      }),
    ]);
  } finally {
    clearTimeout(timer);
  }
}

/** How the owned command itself ended, as its wrapper reported it. */
export type OwnedEnd = { code: number | null; signal: NodeJS.Signals | null };

/** One command started under the wrapper `owned-child.mjs`. */
export type OwnedProcess = {
  /** The wrapper. The command's stdin, stdout and stderr pass through it. */
  readonly child: ChildProcess;
  /** The command and its arguments, for messages. */
  readonly label: string;
  /**
   * The command's own end, once the wrapper has closed. Rejects when the
   * wrapper closed without one: it started nothing, the command could not
   * start, or the wrapper itself died.
   */
  readonly ended: Promise<OwnedEnd>;
};

type OwnedStdio = "ignore" | "pipe" | "inherit";

/** The write end of each wrapper's stop pipe, which this process holds, and its close. */
const held = new WeakMap<
  OwnedProcess,
  {
    stopPipe: { end: () => void } | null;
    gone: Promise<void>;
    stopWaitMs: number;
  }
>();

/**
 * Starts `command` under the wrapper, which leads a process group of its own
 * and ends that group itself. This process sends it no signal: it stops the
 * command with `stopOwnedProcess`, which closes the wrapper's stop pipe.
 * `stopWaitMs` is how long the command gets after TERM before KILL ends its
 * group; a command that stops processes of its own in teardown, such as a
 * nested Playwright run, needs longer than the default.
 * `wrapper` names a stand-in for the wrapper; only the wrapper's own tests
 * set it.
 */
export function spawnOwned(
  command: string,
  args: readonly string[],
  // No time limit or abort signal: past either, Node would signal the wrapper.
  options: Omit<
    SpawnOptions,
    "detached" | "stdio" | "timeout" | "signal" | "killSignal"
  > & {
    stdio?: OwnedStdio | readonly [OwnedStdio, OwnedStdio, OwnedStdio];
  } = {},
  {
    wrapper = OWNED_CHILD,
    stopWaitMs,
  }: { wrapper?: string; stopWaitMs?: number } = {},
): OwnedProcess {
  if (
    stopWaitMs !== undefined &&
    (!Number.isSafeInteger(stopWaitMs) ||
      stopWaitMs < 0 ||
      stopWaitMs > MAX_STOP_WAIT_MS)
  )
    throw new Error(
      `stopWaitMs must be a whole number of ms from 0 to ${MAX_STOP_WAIT_MS}, not ${stopWaitMs}`,
    );
  const { stdio = "pipe", ...rest } = options;
  const three = typeof stdio === "string" ? [stdio, stdio, stdio] : stdio;
  const label = [command, ...args].join(" ");
  const waitFlag =
    stopWaitMs === undefined ? [] : [`--stop-wait-ms=${stopWaitMs}`];
  const child = spawn(
    process.execPath,
    [wrapper, ...waitFlag, command, ...args],
    {
      ...rest,
      detached: true,
      stdio: [...three, "pipe"],
    },
  );
  const pipe = (child.stdio[3] ?? null) as Readable | null;
  let reports = "";
  pipe?.setEncoding("utf8");
  pipe?.on("data", (chunk: string) => {
    reports += chunk;
  });
  // A wrapper that dies can reset the pipe; its end is read from the close.
  pipe?.on("error", () => {});
  const gone = new Promise<void>((resolve) => {
    child.once("close", () => resolve());
    child.once("error", () => {
      if (child.pid === undefined) resolve();
    });
  });
  let spawnError: Error | undefined;
  child.once("error", (error) => {
    spawnError = error;
  });
  const ended = gone.then((): OwnedEnd => {
    if (spawnError) throw spawnError;
    const lines: { ended?: OwnedEnd; refused?: string }[] = [];
    // A wrapper that dies mid-line leaves a cut line; the wrapper's own end is the cause.
    const unread: string[] = [];
    for (const line of reports.split("\n")) {
      if (line === "") continue;
      try {
        lines.push(JSON.parse(line));
      } catch {
        unread.push(line);
      }
    }
    const end = lines.find((line) => line.ended)?.ended;
    if (end) return end;
    const refused = lines.find((line) => line.refused)?.refused;
    const cut = unread.length
      ? `; it left an unreadable report ${JSON.stringify(unread.join("\n"))}`
      : "";
    throw new Error(
      `owned child ${label}: ${refused ?? `its wrapper ended ${child.exitCode}/${child.signalCode} without reporting the command's end`}${cut}`,
    );
  });
  // Callers that only stop the child need not read its end.
  void ended.catch(() => {});
  const owned = { child, label, ended };
  held.set(owned, {
    stopPipe: child.stdio[3] as unknown as { end: () => void } | null,
    gone,
    stopWaitMs: stopWaitMs ?? OWNED_CHILD_DEFAULT_STOP_WAIT_MS,
  });
  return owned;
}

/**
 * Stops an owned command and waits for the end this process can see: the
 * wrapper's close, which comes once the wrapper has exited and every holder
 * of its observed pipes has closed them. That is not proof that every member
 * of its group died: one may have closed those pipes or left the group.
 * Sends no signal. Past `boundMs` it rejects naming the command it could not
 * see end, which may still run: a reported leak, never a signal by number.
 * `boundMs` defaults to the longer of `OWNED_PROCESS_STOP_BOUND_MS` and the
 * wrapper's TERM wait plus a margin.
 */
export async function stopOwnedProcess(
  owned: OwnedProcess,
  boundMs?: number,
): Promise<void> {
  const ours = held.get(owned);
  if (!ours) throw new Error(`${owned.label} was not started by spawnOwned`);
  const bound =
    boundMs ??
    Math.max(OWNED_PROCESS_STOP_BOUND_MS, ours.stopWaitMs + STOP_MARGIN_MS);
  ours.stopPipe?.end();
  await withinBound(
    ours.gone,
    bound,
    `could not see owned child ${owned.label} (wrapper pid ${owned.child.pid ?? "not spawned"}) end; it may still run, and nothing was signalled:`,
  );
}
