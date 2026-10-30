import { mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

/**
 * The folder a `hylla serve` starts in when the test names none: an empty
 * folder of this process's own, in no repository, so it is no project and
 * nothing is copied anywhere.
 *
 * In a Playwright run it sits in the run's open folder (`HYLLA_E2E_OPEN_DIR`),
 * which the run removes. Elsewhere it sits in the system's temporary folder
 * and its owner removes it: vitest after each test file (`serve-folder.setup.ts`),
 * since a vitest worker ends without the process `exit` event; any other
 * process at its `exit`.
 *
 * WHY not the data dir: the e2e data dir sits in this checkout, and serve
 * takes the nearest repository above the folder it starts in as its project.
 */

let ownFolder: string | undefined;

export function takeServeFolder(): string {
  if (ownFolder === undefined) {
    const open = process.env.HYLLA_E2E_OPEN_DIR;
    const base = open !== undefined && open !== "" ? open : tmpdir();
    const made = mkdtempSync(path.join(realpathSync(base), "hylla-serve-"));
    process.once("exit", () => rmSync(made, { recursive: true, force: true }));
    ownFolder = made;
  }
  return ownFolder;
}

/** Removes the serve folder this process took, if it took one. */
export function releaseServeFolder(): void {
  if (ownFolder === undefined) return;
  rmSync(ownFolder, { recursive: true, force: true });
  ownFolder = undefined;
}
