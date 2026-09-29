import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, describe, expect, it } from "vitest";

/**
 * An Apple team id must never be committed: builds read it from the keychain
 * (`apple-team.sh`) at build time, so no tracked file has a reason to hold one.
 *
 * Two checks, because each sees what the other cannot. On a Mac with a signing
 * certificate, the machine's own team is searched for verbatim in every tracked
 * file. Everywhere, including CI with no keychain, every assignment to a
 * team setting must carry a value that is plainly fake.
 */
const scripts = dirname(fileURLToPath(import.meta.url));

function git(cwd: string, ...args: string[]) {
  const run = spawnSync("git", ["-C", cwd, ...args], { encoding: "utf8" });
  return run;
}

const repo = git(scripts, "rev-parse", "--show-toplevel").stdout.trim();

/**
 * Tracked files holding `value`, in the working tree and in the index. Refuses
 * rather than answer when git cannot read the repo, so a broken read is never
 * an empty answer.
 */
function filesHolding(root: string, value: string): string[] {
  const found: string[] = [];
  for (const scope of [[], ["--cached"]]) {
    const run = git(root, "grep", "-l", "-F", ...scope, "-e", value, "--", ".");
    if (run.status !== 0 && (run.status !== 1 || run.stderr !== "")) {
      throw new Error(`git grep ${scope.join(" ")} exit ${run.status}: ${run.stderr}`);
    }
    found.push(...run.stdout.split("\n").filter(Boolean).map((f) => `${scope.join("") || "worktree"}: ${f}`));
  }
  return found;
}

/** This Mac's team, when it has one; never printed. */
function machineTeam(): { team: string | null; why: string } {
  const run = spawnSync("bash", [join(scripts, "apple-team.sh")], { encoding: "utf8" });
  const team = run.stdout.trim();
  if (run.status === 0 && team !== "") return { team, why: "" };
  return { team: null, why: run.stderr.trim() || `apple-team.sh exit ${run.status}` };
}

/** Obviously fake team values the tests use; a real team id never starts with ZZ here. */
const FAKE = /^(ZZ[A-Z0-9]*|X+|ABCDE12345)$/;

/** A team setting assigned a ten-character id: DEVELOPMENT_TEAM, DevelopmentTeam, developmentTeam, development-team. */
const ASSIGNED = /(development[_-]?team)(?:\[[^\]\n]*\])*["']?\s*[=:]\s*["']?([A-Z0-9]{10})\b/gi;
const ID = /^[A-Z0-9]{10}$/;

/** Whether `line` assigns a team setting an id that is not a known fake. */
function assignsRealId(line: string): boolean {
  return [...line.matchAll(ASSIGNED)].some(([, , value]) => ID.test(value) && !FAKE.test(value));
}

const tmp: string[] = [];
afterAll(() => {
  for (const d of tmp) rmSync(d, { recursive: true, force: true });
});

describe("no tracked file holds an Apple team id", () => {
  const machine = machineTeam();

  it.skipIf(machine.team === null)(
    `this Mac's team appears in no tracked file (skipped when none: ${machine.why})`,
    () => {
      expect(filesHolding(repo, machine.team as string)).toEqual([]);
    },
  );

  it("no tracked file assigns a team setting a real-looking id", () => {
    const run = git(repo, "grep", "-n", "-I", "-i", "-E", "development[_-]?team", "--", ".");
    expect(run.stderr).toBe("");
    expect([0, 1]).toContain(run.status);
    // Rows are `path:line:text`; only the location is reported, never the value.
    const hits = run.stdout
      .split("\n")
      .filter(Boolean)
      .flatMap((row) => {
        const [path, line, ...text] = row.split(":");
        return assignsRealId(text.join(":")) ? [`${path}:${line}`] : [];
      });
    expect(hits).toEqual([]);
  });

  it("the verbatim search finds a committed id (positive control)", () => {
    const root = mkdtempSync(join(tmpdir(), "team-guard-"));
    tmp.push(root);
    const value = "ZZ9GUARD01";
    writeFileSync(join(root, "clean.txt"), "nothing here\n");
    writeFileSync(join(root, "leak.pbxproj"), `DEVELOPMENT_TEAM = ${value};\n`);
    for (const args of [
      ["init", "-q", "-b", "main", "."],
      ["add", "-A"],
      ["-c", "user.email=t@t.t", "-c", "user.name=t", "commit", "-qm", "leak"],
    ])
      expect(git(root, ...args).status).toBe(0);
    expect(filesHolding(root, value)).toEqual(["worktree: leak.pbxproj", "--cached: leak.pbxproj"]);
  });

  it("the assignment scan flags every spelling of a real-looking id (positive control)", () => {
    // Built at run time, so this file's own bytes hold no real-looking id.
    const real = ["QW3RTY", "7UI9"].join("");
    for (const line of [
      `DEVELOPMENT_TEAM = ${real};`,
      `"DEVELOPMENT_TEAM[sdk=iphoneos*]" = ${real};`,
      `DevelopmentTeam = ${real};`,
      `"developmentTeam": "${real}"`,
      `development-team = "${real}"`,
      `APPLE_DEVELOPMENT_TEAM=${real} pnpm ios:build`,
      `export APPLE_DEVELOPMENT_TEAM='${real}'`,
    ])
      expect(assignsRealId(line), line).toBe(true);
    for (const line of [
      "DEVELOPMENT_TEAM = ZZ9TESTTEA;",
      "DEVELOPMENT_TEAM = ABCDE12345;",
      "APPLE_DEVELOPMENT_TEAM=XXXXXXXXXX self-pair.sh",
      'APPLE_DEVELOPMENT_TEAM="$team"',
      "DEVELOPMENT_TEAM = %s;",
    ])
      expect(assignsRealId(line), line).toBe(false);
  });
});
