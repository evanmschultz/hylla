/**
 * Where an e2e run's open folder lives, and which earlier runs' folders a run
 * may sweep.
 *
 * The folder sits in the system's temporary folder, never the checkout, so a
 * project a spec makes there is in no git repository unless the spec makes it
 * one. The temporary folder is SHARED by every checkout on the machine, so each
 * checkout gets its own parent inside it: a run's sweep then reaches only its
 * own checkout's runs, never a folder another lane's live run is still using.
 */
import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { CAPTURE_FILE } from "./e2e-failure-evidence";

/**
 * The shared directory every checkout's parent sits under. Deliberately NOT
 * `hylla-e2e-open-run-*`, the shape a checkout without this module sweeps out
 * of the bare temporary folder, so such a checkout cannot delete it either.
 */
export const OPEN_ROOTS_DIR = "hylla-e2e-open";

/**
 * The checkout's own parent for open folders. Keyed by a hash of the checkout's
 * real path, so two checkouts with the same directory name still differ; the
 * name rides along only so a person can tell the folders apart.
 */
export function openRootsParentFor(toplevel: string, tmp: string): string {
  const key = createHash("sha256").update(toplevel).digest("hex").slice(0, 16);
  const name = path.basename(toplevel).replace(/[^A-Za-z0-9._-]/g, "_");
  return path.join(tmp, OPEN_ROOTS_DIR, `${name}-${key}`);
}

/** This run's open folder, inside its checkout's own parent. */
export function openRootFor(
  toplevel: string,
  tmp: string,
  runId: string,
): string {
  return path.join(openRootsParentFor(toplevel, tmp), runId);
}

/**
 * A run folder's name as the configs mint it: `run-<ISO time>`, with the
 * `-<config>-<uuid>` tail `fixtureOutputDir` adds. Nothing else is swept.
 */
export const RUN_NAME =
  /^run-\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}-\d{3}Z(?:-[A-Za-z0-9-]+)?$/;

/** One `pnpm test:e2e` makes a run per config, five, so this keeps the last whole suite. */
export const RETAINED_RUNS = 5;

/**
 * Older runs that failed or never finished, kept past the newest band so a
 * failure's trace outlives the next whole suite.
 */
export const RETAINED_FAILED_RUNS = 5;

/**
 * The file beside a run folder that names the pid of the runner that made it.
 * Not inside the folder: Playwright empties `outputDir` after the config loads.
 */
export const OWNER_SUFFIX = ".runner";

/** What a failed test leaves in its own folder, and nothing else does. */
const FAILURE_EVIDENCE = ["trace.zip", CAPTURE_FILE];

/** Whether a test in this run failed and left its evidence. */
function holdsFailure(run: string): boolean {
  try {
    return readdirSync(run, { withFileTypes: true }).some(
      (entry) =>
        entry.isDirectory() &&
        FAILURE_EVIDENCE.some((file) =>
          existsSync(path.join(run, entry.name, file)),
        ),
    );
  } catch {
    // Unreadable evidence is not proof that a run is safe to remove.
    return true;
  }
}

/** Whether the run finished green and left no failure evidence. */
function provenGreen(run: string): boolean {
  try {
    const result = JSON.parse(
      readFileSync(path.join(run, ".last-run.json"), "utf8"),
    );
    return (
      result?.status === "passed" &&
      Array.isArray(result.failedTests) &&
      result.failedTests.length === 0 &&
      !holdsFailure(run)
    );
  } catch {
    return false;
  }
}

/**
 * Asks whether `pid` exists, and throws its errno when it does not answer yes.
 * Injected so tests send no signal.
 */
export type ProbePid = (pid: number) => void;

/**
 * Signal 0: the kernel checks that the pid exists and sends nothing. Only
 * {@link ownerAlive} calls it, with a pid it has checked is a single process.
 */
export const signalZero: ProbePid = (pid) => {
  process.kill(pid, 0);
};

/**
 * How long a marker whose pid cannot be read keeps its run. Past this the run
 * counts as dead, so a broken marker never keeps a folder for ever.
 */
export const UNREADABLE_OWNER_MAX_AGE_MS = 24 * 60 * 60 * 1000;

/** The largest pid `process.kill` takes: it refuses a number past int32. */
const MAX_PID = 2 ** 31 - 1;

/**
 * Whether the runner named beside the run folder still lives. Every doubt
 * keeps the run, since a wrong "dead" deletes a live run's folder:
 * - no marker: no runner claimed the run, so it is dead;
 * - a marker that cannot be read, or holds anything but a pid above 1 (0 and
 *   negative numbers name process groups, 1 is the system's first process): alive until the
 *   marker is {@link UNREADABLE_OWNER_MAX_AGE_MS} old, then dead;
 * - the probe answers, or fails with EPERM (the process exists under another
 *   user), or with an errno it does not know: alive. Only ESRCH is dead.
 * A pid that a new process reused keeps the run too; the next sweep after that
 * process ends removes it.
 */
export function ownerAlive(
  root: string,
  name: string,
  probe: ProbePid = signalZero,
  now: number = Date.now(),
): boolean {
  const marker = path.join(root, `${name}${OWNER_SUFFIX}`);
  let text: string;
  try {
    text = readFileSync(marker, "utf8").trim();
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return false;
    return markerFresh(marker, now);
  }
  const pid = /^\d{1,10}$/.test(text) ? Number(text) : Number.NaN;
  if (!(pid > 1 && pid <= MAX_PID)) return markerFresh(marker, now);
  try {
    probe(pid);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code !== "ESRCH";
  }
}

/** Whether an unreadable marker is still young enough to keep its run. */
function markerFresh(marker: string, now: number): boolean {
  try {
    return now - statSync(marker).mtimeMs < UNREADABLE_OWNER_MAX_AGE_MS;
  } catch (error) {
    // Gone since the read: no runner holds it. Any other doubt keeps the run.
    return (error as NodeJS.ErrnoException).code !== "ENOENT";
  }
}

/** Marks `runId` as owned by this process, so no other run's sweep removes it. */
export function claimRun(root: string, runId: string): void {
  writeFileSync(
    path.join(root, `${runId}${OWNER_SUFFIX}`),
    String(process.pid),
  );
}

export type RunEntry = { name: string; green: boolean; live: boolean };

function checkBound(name: string, value: number): void {
  if (!Number.isSafeInteger(value) || value < 0)
    throw new Error(`${name} must be a non-negative safe integer`);
}

/**
 * The runs to remove: every run-named entry except the newest `retain`, the
 * newest `retainFailed` older ones that are not proven green, and any live one.
 * Names sort by their time stamp, so name order is age order.
 */
export function runsToRemove(
  runs: readonly RunEntry[],
  retain: number,
  retainFailed: number,
): string[] {
  checkBound("retain", retain);
  checkBound("retainFailed", retainFailed);
  const newestFirst = runs
    .filter((run) => RUN_NAME.test(run.name))
    .sort((a, b) => (a.name < b.name ? 1 : a.name > b.name ? -1 : 0));
  let failedKept = 0;
  const remove: string[] = [];
  newestFirst.forEach((run, index) => {
    if (index < retain || run.live) return;
    if (!run.green && failedKept < retainFailed) {
      failedKept += 1;
      return;
    }
    remove.push(run.name);
  });
  return remove.sort();
}

/**
 * Bounds the run folders directly under `root` by {@link runsToRemove}, then
 * removes each run-named folder in `companions` (the pinned binaries, the open
 * folders) whose run is no longer kept and whose runner is gone. Symlinks and
 * other names are never touched. Returns the run folders removed from `root`.
 * `probe` is how {@link ownerAlive} asks after a runner.
 */
export function sweepRuns(
  root: string,
  retain: number,
  retainFailed: number = RETAINED_FAILED_RUNS,
  companions: readonly string[] = [],
  probe: ProbePid = signalZero,
): string[] {
  checkBound("retain", retain);
  checkBound("retainFailed", retainFailed);
  const now = Date.now();
  const alive = (name: string) => ownerAlive(root, name, probe, now);
  const runs = readdirSync(root, { withFileTypes: true })
    .filter((entry) => entry.isDirectory() && RUN_NAME.test(entry.name))
    .map((entry) => ({
      name: entry.name,
      green: provenGreen(path.join(root, entry.name)),
      live: alive(entry.name),
    }));
  const remove = runsToRemove(runs, retain, retainFailed);
  const removed = new Set(remove);
  const kept = new Set(
    runs.map((run) => run.name).filter((name) => !removed.has(name)),
  );
  for (const run of runs)
    if (kept.has(run.name) && !run.green)
      console.info(
        `[hylla-e2e] retained failure or unfinished evidence: ${path.join(root, run.name)}`,
      );
  for (const name of remove)
    rmSync(path.join(root, name), { recursive: true, force: true });
  for (const entry of readdirSync(root, { withFileTypes: true })) {
    if (!entry.isFile() || !entry.name.endsWith(OWNER_SUFFIX)) continue;
    const name = entry.name.slice(0, -OWNER_SUFFIX.length);
    if (RUN_NAME.test(name) && !kept.has(name) && !alive(name))
      rmSync(path.join(root, entry.name), { force: true });
  }
  for (const companion of companions) {
    if (!existsSync(companion)) continue;
    for (const entry of readdirSync(companion, { withFileTypes: true })) {
      if (
        entry.isDirectory() &&
        RUN_NAME.test(entry.name) &&
        !kept.has(entry.name) &&
        !alive(entry.name)
      )
        rmSync(path.join(companion, entry.name), {
          recursive: true,
          force: true,
        });
    }
  }
  return remove;
}

/** Makes this run's open folder; the run's sweep bounds the others. */
export function prepareOpenRoot(opts: {
  toplevel: string;
  tmp: string;
  runId: string;
}): string {
  const openRoot = openRootFor(opts.toplevel, opts.tmp, opts.runId);
  mkdirSync(openRoot, { recursive: true });
  return openRoot;
}
