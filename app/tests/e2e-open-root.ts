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
} from "node:fs";
import path from "node:path";
import { CAPTURE_FILE } from "./e2e-failure-evidence";

/**
 * The shared directory every checkout's parent sits under. Deliberately NOT
 * `hylla-e2e-open-run-*`, the shape a checkout without this module sweeps out
 * of the bare temporary folder, so such a checkout cannot delete it either.
 */
export const OPEN_ROOTS_DIR = "hylla-e2e-open";

/** Prefix every run-keyed directory carries; the sweep matches only these. */
export const RUN_PREFIX = "run-";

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

/** Only proven-green runs count toward the declared retention bound. */
export function sweepRuns(
  root: string,
  retain?: number,
  retainFailed?: number | boolean,
): string[] {
  if (retain !== undefined && (!Number.isSafeInteger(retain) || retain < 0))
    throw new Error("retain must be a non-negative safe integer");
  if (
    retainFailed !== undefined &&
    typeof retainFailed !== "boolean" &&
    (!Number.isSafeInteger(retainFailed) || retainFailed < 0)
  )
    throw new Error(
      "retainFailed must be a non-negative safe integer or boolean",
    );
  // Compatibility arguments cannot authorize deletion of failure evidence.
  if (retain === undefined) return [];
  const stale = readdirSync(root, { withFileTypes: true })
    .filter((entry) => entry.isDirectory() && entry.name.startsWith(RUN_PREFIX))
    .map((entry) => entry.name)
    .filter((entry) => {
      const run = path.join(root, entry);
      try {
        const result = JSON.parse(
          readFileSync(path.join(run, ".last-run.json"), "utf8"),
        );
        if (
          result?.status === "passed" &&
          Array.isArray(result.failedTests) &&
          result.failedTests.length === 0 &&
          !holdsFailure(run)
        )
          return true;
      } catch {
        // An incomplete or unreadable run is not proven safe to remove.
      }
      console.info(
        `[hylla-e2e] retained failure or unfinished evidence: ${run}`,
      );
      return false;
    })
    .sort()
    .slice(0, retain === 0 ? undefined : -retain);
  for (const entry of stale) {
    rmSync(path.join(root, entry), { recursive: true, force: true });
  }
  return stale;
}

/** Open folders without a proven-green result remain available to their lane. */
export function prepareOpenRoot(opts: {
  toplevel: string;
  tmp: string;
  runId: string;
  retain?: number;
}): string {
  const openRoot = openRootFor(opts.toplevel, opts.tmp, opts.runId);
  mkdirSync(openRoot, { recursive: true });
  sweepRuns(path.dirname(openRoot), opts.retain);
  return openRoot;
}
