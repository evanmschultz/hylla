import { realpathSync } from "node:fs";
import path from "node:path";

/**
 * The real path of `dir` as far as it exists, with the part not made yet
 * joined on, so a link that leads into the checkout is judged where it leads.
 */
function realAsFarAsItExists(dir: string): string {
  const abs = path.resolve(dir);
  let existing = abs;
  for (;;) {
    try {
      return path.join(realpathSync(existing), path.relative(existing, abs));
    } catch (e) {
      if ((e as NodeJS.ErrnoException).code !== "ENOENT") throw e;
      const up = path.dirname(existing);
      if (up === existing) return abs;
      existing = up;
    }
  }
}

/** The checkout this app folder is in, by its real path. */
export const CHECKOUT = realAsFarAsItExists(
  path.resolve(import.meta.dirname, "..", ".."),
);

/** Whether `real` is `root` or a folder in it; both real paths. */
function within(root: string, real: string): boolean {
  const rel = path.relative(root, real);
  return !(
    rel === ".." ||
    rel.startsWith(`..${path.sep}`) ||
    path.isAbsolute(rel)
  );
}

/**
 * Where the e2e run keeps its per-run folders (`runsRoot` in
 * `playwright.config.ts`), its data dir among them.
 */
export const E2E_RUNS = path.join(CHECKOUT, "app", "test-results");

/**
 * Throws, naming `what` and `dir`, when the data dir `dir` is inside this
 * checkout anywhere but the e2e run folders.
 *
 * WHY the one exception: the e2e data dir is minted per run under
 * `app/test-results`, which git ignores and the run's own retention prunes;
 * any other data dir in the checkout puts databases among tracked files or in
 * the checkout's own `.hylla`.
 */
export function refuseDataDirInCheckout(dir: string, what: string): void {
  const real = realAsFarAsItExists(dir);
  if (!within(CHECKOUT, real) || within(E2E_RUNS, real)) return;
  throw new Error(
    `${what} (${dir}) is inside this checkout (${CHECKOUT}) and not under ` +
      `the e2e run folders (${E2E_RUNS}). Give it a folder of the test's own ` +
      "outside the checkout.",
  );
}

/**
 * Throws, naming `what` and `dir`, when `dir` is this checkout or any folder in
 * it, before a test starts a Hylla host there.
 *
 * WHY: Hylla takes the repository a host starts in as the project it copies
 * attached files into, under its `.hylla` folder, which git ignores. A host
 * started anywhere in this checkout writes into the checkout's own `.hylla`,
 * where the developer's real attachments live, and nothing shows it.
 */
export function refuseInCheckout(dir: string, what: string): void {
  if (!within(CHECKOUT, realAsFarAsItExists(dir))) return;
  throw new Error(
    `${what} (${dir}) is inside this checkout (${CHECKOUT}): a Hylla host started ` +
      "there copies files into the checkout's own .hylla folder. Give it a folder " +
      "of the test's own outside the checkout.",
  );
}
