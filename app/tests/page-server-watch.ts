import { existsSync, readFileSync } from "node:fs";

/** How often the runner looks for its page server's failure file. */
export const PAGE_SERVER_WATCH_MS = 250;

export type PageServerWatchOptions = {
  /** Stops this run. The runner's own interrupt drains its workers and reports. */
  interrupt?: () => void;
  /** Prints the one line that names why the run stopped. */
  report?: (line: string) => void;
  intervalMs?: number;
};

/**
 * Interrupts this process once when its page server's supervisor leaves a
 * failure file at `failureFile`. The supervisor only writes the file; the
 * runner, which holds itself, is the one that signals. A file already there
 * is refused and left in place: it may be an earlier run's cause nobody has
 * read, and removing it could also erase this run's own. Polled, not
 * `fs.watch`, which misses events on some file systems; the timer is unref'd,
 * so it never keeps a finished run alive.
 */
export function watchPageServerFailure(
  failureFile: string,
  {
    interrupt = () => process.kill(process.pid, "SIGINT"),
    report = (line) => process.stderr.write(`${line}\n`),
    intervalMs = PAGE_SERVER_WATCH_MS,
  }: PageServerWatchOptions = {},
): { stop: () => void } {
  if (existsSync(failureFile))
    throw new Error(
      `a page-server failure file is already at ${failureFile}; read it and remove it before this run`,
    );
  const timer = setInterval(() => {
    let text: string;
    try {
      text = readFileSync(failureFile, "utf8");
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") return;
      text = "";
    }
    clearInterval(timer);
    report(`[hylla-e2e] stopping the run: ${causeOf(text, failureFile)}`);
    interrupt();
  }, intervalMs);
  timer.unref();
  return { stop: () => clearInterval(timer) };
}

/** The cause the file names, on one line; an unreadable file still stops the run. */
function causeOf(text: string, failureFile: string): string {
  try {
    const message: unknown = JSON.parse(text).message;
    if (typeof message === "string" && message !== "")
      return message.replace(/\s*\n\s*/g, " ");
  } catch {
    // Reported below.
  }
  return `page server failed; its failure file ${failureFile} is unreadable`;
}
