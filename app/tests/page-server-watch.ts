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
 * so it never keeps a finished run alive. One watch per file in a process. A
 * run starts its watch with `watchPageServerForRun`.
 */
export function watchPageServerFailure(
  failureFile: string,
  {
    interrupt = () => process.kill(process.pid, "SIGINT"),
    report = (line) => process.stderr.write(`${line}\n`),
    intervalMs = PAGE_SERVER_WATCH_MS,
  }: PageServerWatchOptions = {},
): { stop: () => void } {
  if (watching.has(failureFile))
    throw new Error(
      `${failureFile} is already watched by this process; stop that watch first`,
    );
  if (existsSync(failureFile))
    throw new Error(
      `a page-server failure file is already at ${failureFile}; read it and remove it before this run`,
    );
  // Safe to call twice: a later watch on the same file keeps its own entry.
  const stop = (): void => {
    clearInterval(timer);
    if (watching.get(failureFile) === stop) watching.delete(failureFile);
  };
  const timer = setInterval(() => {
    let text: string;
    try {
      text = readFileSync(failureFile, "utf8");
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") return;
      text = "";
    }
    stop();
    report(`[hylla-e2e] stopping the run: ${causeOf(text, failureFile)}`);
    interrupt();
  }, intervalMs);
  timer.unref();
  watching.set(failureFile, stop);
  return { stop };
}

/** The watches this process runs, by the file each waits for. */
const watching = new Map<string, () => void>();

/**
 * The watch one run owns, started by its global setup and ended by the stop
 * returned, which that setup's teardown calls. Playwright starts the web
 * servers before global setup, so a page server that already failed has its
 * file here and this throws, naming it: the run fails with the cause in
 * place. It first ends every watch this process runs, taking each for an
 * earlier run's: one run at a time per process is assumed, not checked.
 */
export function watchPageServerForRun(failureFile: string): () => void {
  stopPageServerWatches();
  return watchPageServerFailure(failureFile).stop;
}

/**
 * Ends every watch this process started, so no timer of a finished run fires
 * in a process that lives on.
 */
export function stopPageServerWatches(): void {
  for (const stop of [...watching.values()]) stop();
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
