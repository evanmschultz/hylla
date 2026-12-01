import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, cpSync, mkdirSync, mkdtempSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, afterEach, beforeAll } from "vitest";
import { linkStubTool } from "./keychainFixture";

/**
 * A throwaway repo shaped like this one, holding the real bytes of the signed
 * build scripts. Those scripts read the repo they live in — they `cd` to their
 * own parent and resolve its toplevel — so a guard is only observable against a
 * repo built for the case.
 *
 * Team values start with `ZZ`, which the tracked-file guard treats as fake.
 */
export const TEAM = "ZZ9TESTTEAM";
export const genRel = "mobile/src-tauri/gen/apple";
export const pbxRel = `${genRel}/hylla-mobile.xcodeproj/project.pbxproj`;

const scripts = dirname(fileURLToPath(import.meta.url));

/** Every scratch dir a test made; each is removed after its test. */
export const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true });
});

/** The build scripts and the team lookup they call, as the repo lays them out. */
export function copyScripts(root: string) {
  mkdirSync(join(root, "mobile/scripts"), { recursive: true });
  for (const name of ["ios-build-sim-signed.sh", "ios-testflight.sh", "apple-team.sh"]) {
    copyFileSync(join(scripts, name), join(root, "mobile/scripts", name));
  }
  // With the mode the repo gives it: PATH skips a file that cannot execute.
  const registerShim = join(scripts, "register-devices/xcodebuild");
  const shim = join(root, "mobile/scripts/register-devices/xcodebuild");
  mkdirSync(dirname(shim), { recursive: true });
  copyFileSync(registerShim, shim);
  chmodSync(shim, statSync(registerShim).mode & 0o777);
}

/**
 * One committed repo per variant per test file, built on first use. Each test
 * gets a copy, so the git starts that build it stay out of every test.
 */
const templates = new Map<boolean, string>();
afterAll(() => {
  for (const template of templates.values()) rmSync(template, { recursive: true, force: true });
  templates.clear();
});

function template(tauri: boolean): string {
  let root = templates.get(tauri);
  if (root === undefined) {
    root = buildRepo(tauri);
    templates.set(tauri, root);
  }
  return root;
}

/**
 * Builds the repos the listed variants need before any test runs, so no test
 * pays for them. The bound is a wait on the system's `git`, not a limit on our
 * code; never use it to cover a wait on our code.
 */
export function warmFixtureRepos(...variants: { tauri: boolean }[]) {
  beforeAll(() => {
    for (const { tauri } of variants) template(tauri);
  }, 120_000);
}

/**
 * `tauri: true` adds a stand-in for the tauri build, which writes the id where
 * tauri writes it (stub-tools.sh says what else it does on request).
 */
export function fixtureRepo({ tauri = false } = {}): string {
  const root = mkdtempSync(join(tmpdir(), "ios-signed-"));
  roots.push(root);
  // verbatimSymlinks keeps the tauri stub's link pointing at the shared stub.
  cpSync(template(tauri), root, { recursive: true, verbatimSymlinks: true });
  return root;
}

function buildRepo(tauri: boolean): string {
  const root = mkdtempSync(join(tmpdir(), "ios-signed-template-"));
  const write = (rel: string, body: string) => {
    mkdirSync(dirname(join(root, rel)), { recursive: true });
    writeFileSync(join(root, rel), body);
  };
  write("other.txt", "a tracked file the team id is not in\n");
  write(pbxRel, "generated project\n");
  write(`${genRel}/.gitignore`, "build/\n");
  write("mobile/src-tauri/tauri.conf.json", JSON.stringify({ productName: "Hylla", identifier: "io.hylla.mobile" }));
  copyScripts(root);
  if (tauri) {
    write("mobile/scripts/ios-clear-sim-output.sh", "exit 0\n");
    linkStubTool(join(root, "mobile/node_modules/.bin"), "tauri");
  }
  git(root, "init", "-q", "-b", "main", ".");
  // A commit otherwise starts a detached `git maintenance run --auto`, which
  // writes and removes .git/objects/maintenance.lock while a test copies the
  // repo. Set before the first commit, it holds for the template and every copy.
  git(root, "config", "maintenance.auto", "false");
  commitAll(root, "init");
  return root;
}

export function commitAll(root: string, message: string) {
  git(root, "add", "-A");
  git(root, "-c", "user.email=t@t.t", "-c", "user.name=t", "commit", "-qm", message);
}

export function git(root: string, ...args: string[]) {
  const run = spawnSync("git", ["-C", root, ...args], { encoding: "utf8" });
  if (run.status !== 0) throw new Error(`git ${args.join(" ")}: ${run.stderr}`);
  return run.stdout;
}
