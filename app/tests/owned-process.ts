import type { ChildProcess } from "node:child_process";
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

/** The caller owns this detached child's group, never a name-based process match. */
export async function stopOwnedProcess(
  child: ChildProcess,
  closed: Promise<unknown>,
): Promise<void> {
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
