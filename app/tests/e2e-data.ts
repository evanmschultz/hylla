import { lstatSync } from "node:fs";
import path from "node:path";
import { E2E_RUNS } from "./checkout-own";

// The run and its data folders can be absent when the config loads. Never
// follow a pre-existing link, even one whose target does not exist yet.
function linked(dir: string) {
  return lstatSync(dir, { throwIfNoEntry: false })?.isSymbolicLink();
}

export function runRoot(runId = process.env.HYLLA_E2E_RUN_ID) {
  if (!runId || !/^[a-zA-Z0-9_-]+$/.test(runId)) {
    throw new Error("The page suite needs a single folder name as its run id.");
  }
  const root = path.join(E2E_RUNS, runId);
  if (linked(E2E_RUNS) || linked(root)) {
    throw new Error(
      "The page suite's temporary folder cannot be a symbolic link.",
    );
  }
  return root;
}

/**
 * Language servers write into their source tree, so the devserver roots them
 * in copies under this data folder, never in the checkout. The CLI and the
 * devserver share its settings.db so sessions see the board on screen. The
 * devserver refuses any other work.db: resumed runs project into this one.
 */
export function setRunData(env: NodeJS.ProcessEnv, root: string, dir: string) {
  // All data folders are direct children, including private spec backends.
  if (path.dirname(dir) !== root || path.resolve(dir) !== dir || linked(dir)) {
    throw new Error(
      "HYLLA_DATA_DIR must be inside the run's temporary folder, not a link.",
    );
  }
  const paths = {
    HYLLA_DATA_DIR: dir,
    HYLLA_SETTINGS_DB: path.join(dir, "settings.db"),
    HYLLA_WORK_DB: path.join(dir, "work.db"),
  };
  Object.assign(env, paths);
  return paths;
}

/** Keep the suite's paths intact when a spec starts a private backend. */
export function backendEnv(
  dir: string,
  parent: NodeJS.ProcessEnv = process.env,
) {
  const env = { ...parent };
  setRunData(env, runRoot(parent.HYLLA_E2E_RUN_ID), dir);
  return env;
}
