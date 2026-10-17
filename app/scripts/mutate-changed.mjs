#!/usr/bin/env node
// Runs Stryker on only the source files this checkout changed against a base
// (default `main`): committed changes since the merge base plus uncommitted
// ones. Mutating the whole app is hours; a lane needs its own diff. Extra
// arguments go to `stryker run` as they are (e.g. `--concurrency 2`).
//
//   pnpm mutate:changed
//   HYLLA_MUTATE_BASE=origin/main pnpm mutate:changed -- --concurrency 2

import { execFileSync, spawnSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const base = process.env.HYLLA_MUTATE_BASE ?? "main";

function git(args) {
  return execFileSync("git", args, { cwd: appDir, encoding: "utf8" });
}

const top = git(["rev-parse", "--show-toplevel"]).trim();
const mergeBase = git(["merge-base", base, "HEAD"]).trim();
// `--relative` gives paths under app/ only, relative to app/. Deleted files
// are left out: there is nothing left to mutate.
const changed = new Set(
  [
    ...git(["diff", "--name-only", "--relative", "--diff-filter=AMR", mergeBase]).split("\n"),
    ...git(["ls-files", "--others", "--exclude-standard"]).split("\n"),
  ].filter(Boolean),
);

const isSource = (file) =>
  /^src\/.+\.tsx?$/.test(file) &&
  !/\.test(-support)?\.tsx?$/.test(file) &&
  !file.endsWith(".d.ts");

const targets = [...changed].filter(isSource).sort();
if (targets.length === 0) {
  console.log(
    `mutate:changed: no source file under app/src changed against ${base} (merge base ${mergeBase.slice(0, 12)} in ${top}); nothing to mutate.`,
  );
  process.exit(0);
}

console.log(`mutate:changed: ${targets.length} file(s) against ${base}:\n  ${targets.join("\n  ")}`);
const extra = process.argv.slice(2).filter((arg, i) => !(i === 0 && arg === "--"));
const run = spawnSync(
  "pnpm",
  ["exec", "stryker", "run", "--mutate", targets.join(","), ...extra],
  { cwd: appDir, stdio: "inherit" },
);
if (run.error) throw run.error;
process.exit(run.status ?? 1);
