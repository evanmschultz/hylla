import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach } from "vitest";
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
 * `tauri: true` adds a stand-in for the tauri build, which writes the id where
 * tauri writes it (stub-tools.sh says what else it does on request).
 */
export function fixtureRepo({ tauri = false } = {}): string {
  const root = mkdtempSync(join(tmpdir(), "ios-signed-"));
  roots.push(root);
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
