import { existsSync, readFileSync } from "node:fs";

/** How often the runner looks for its page server's failure file. */
export const PAGE_SERVER_WATCH_MS = 250;

/**
 * Reads in a row that may fail with anything but "no such file" before the
 * watch takes the file as there but unreadable. One failed read, such as too
 * many open files for a moment, is not a page server's failure.
 */
export const PAGE_SERVER_READ_TRIES = 4;

export type PageServerWatchOptions = {
  /** Stops this run. The runner's own interrupt drains its workers and reports. */
  interrupt?: () => void;
  /** Prints the one line that names why the run stopped. */
  report?: (line: string) => void;
  intervalMs?: number;
  /** Reads the failure file. */
  read?: (file: string) => string;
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
    read = (file) => readFileSync(file, "utf8"),
  }: PageServerWatchOptions = {},
): { stop: () => void } {
  if (watching.has(failureFile))
    throw new Error(
      `${failureFile} is already watched by this process; stop that watch first`,
    );
  if (existsSync(failureFile)) {
    let text = "";
    try {
      text = read(failureFile);
    } catch {
      // Named unreadable below.
    }
    throw new Error(
      `a page-server failure file is already at ${failureFile}: ${causeOf(text, failureFile)}. It is an earlier run's, or this run's page server failed before its watch started; read it and remove it before the next run`,
    );
  }
  // Safe to call twice: a later watch on the same file keeps its own entry.
  const stop = (): void => {
    clearInterval(timer);
    if (watching.get(failureFile) === stop) watching.delete(failureFile);
  };
  let failedReads = 0;
  const timer = setInterval(() => {
    let text: string;
    try {
      text = read(failureFile);
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") {
        failedReads = 0;
        return;
      }
      failedReads += 1;
      if (failedReads < PAGE_SERVER_READ_TRIES) return;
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
export function watchPageServerForRun(
  failureFile: string,
  options: PageServerWatchOptions = {},
): () => void {
  stopPageServerWatches();
  return watchPageServerFailure(failureFile, options).stop;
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
