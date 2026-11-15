import {
  type ChildProcess,
  type SpawnOptions,
  spawn,
} from "node:child_process";
import { FixtureBoundExpired } from "./fixture-bound";

export const OWNED_PROCESS_STOP_BOUND_MS = 5_000;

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

/** Children this process spawned detached, each the leader of its own group. */
const groupLeaders = new WeakSet<ChildProcess>();

/**
 * Spawns `command` detached, so the child leads its own process group and
 * `stopOwnedProcess` may signal that group by the child's pid.
 */
export function spawnOwned(
  command: string,
  args: readonly string[],
  options: Omit<SpawnOptions, "detached"> = {},
): ChildProcess {
  const child = spawn(command, args, { ...options, detached: true });
  groupLeaders.add(child);
  return child;
}

/**
 * Ends the group of a child `spawnOwned` started; never a name-based process
 * match. Any other child is refused before a signal: its pid need not name a
 * group of its own. The guard only shows the caller used the helper. The
 * signal still names the group by number, and the exit-field check below does
 * not prove that number is still this child's: unverified, to be replaced by
 * a wrapper that ends its own group (card
 * unsafe-browser-test-scripts-signal-a-process-they-do-not-hold-2026-11-15).
 */
export async function stopOwnedProcess(
  child: ChildProcess,
  closed: Promise<unknown>,
): Promise<void> {
  if (!groupLeaders.has(child))
    throw new Error(
      `owned child pid=${child.pid ?? "not spawned"} was not spawned by spawnOwned; refusing a group signal`,
    );
  if (
    child.pid !== undefined &&
    child.exitCode === null &&
    child.signalCode === null
  ) {
    try {
      process.kill(-child.pid, "SIGTERM");
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "ESRCH") throw error;
      // Exit can win the race with the signal; the close event still must join.
    }
  }
  await withinBound(
    closed,
    OWNED_PROCESS_STOP_BOUND_MS,
    `owned child pid=${child.pid ?? "not spawned"} cleanup`,
  );
}
