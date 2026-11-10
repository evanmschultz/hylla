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

/**
 * Every spelling `development[_-]?team` admits, as literals. git grep searches
 * fixed strings with a fast literal matcher, where a case-insensitive regex
 * walks every byte of every tracked file through the regex engine; the two
 * select the same lines, and the regex was too slow for a hosted runner.
 */
const TEAM_KEYS = ["development_team", "development-team", "developmentteam"];

/**
 * `path:line` of every tracked text file line assigning a team setting a
 * real-looking id. Only the location is reported, never the value.
 */
function assignmentHits(root: string): string[] {
  const keys = TEAM_KEYS.flatMap((k) => ["-e", k]);
  const run = git(root, "grep", "-n", "-I", "-i", "-F", ...keys, "--", ".");
  if (run.status !== 0 && (run.status !== 1 || run.stderr !== "")) {
    throw new Error(`git grep exit ${run.status}: ${run.stderr}`);
  }
  // Rows are `path:line:text`.
  return run.stdout
    .split("\n")
    .filter(Boolean)
    .flatMap((row) => {
      const [path, line, ...text] = row.split(":");
      return assignsRealId(text.join(":")) ? [`${path}:${line}`] : [];
    });
}

/** A committed scratch repo holding `files`; removed after the suite. */
function scratchRepo(files: Record<string, string>): string {
  const root = mkdtempSync(join(tmpdir(), "team-guard-"));
  tmp.push(root);
  for (const [name, body] of Object.entries(files)) writeFileSync(join(root, name), body);
  for (const args of [
    ["init", "-q", "-b", "main", "."],
    ["add", "-A"],
    ["-c", "user.email=t@t.t", "-c", "user.name=t", "commit", "-qm", "leak"],
  ])
    expect(git(root, ...args).status).toBe(0);
  return root;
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
    expect(assignmentHits(repo)).toEqual([]);
  });

  it("the verbatim search finds a committed id (positive control)", () => {
    const value = "ZZ9GUARD01";
    const root = scratchRepo({
      "clean.txt": "nothing here\n",
      "leak.pbxproj": `DEVELOPMENT_TEAM = ${value};\n`,
    });
    expect(filesHolding(root, value)).toEqual(["worktree: leak.pbxproj", "--cached: leak.pbxproj"]);
  });

  it("the tracked-file scan finds every spelling of a committed real-looking id (positive control)", () => {
    // Built at run time, so this file's own bytes hold no real-looking id.
    const real = ["QW3RTY", "7UI9"].join("");
    const root = scratchRepo({
      "clean.txt": "development team, spelt out, assigns nothing\n",
      "fake.pbxproj": "DEVELOPMENT_TEAM = ZZ9TESTTEA;\n",
      "a.pbxproj": `\t\t\t\tDEVELOPMENT_TEAM = ${real};\n`,
      "b.pbxproj": `"DEVELOPMENT_TEAM[sdk=iphoneos*]" = ${real};\n`,
      "c.plist": `DevelopmentTeam = ${real};\n`,
      "d.json": `{\n  "developmentTeam": "${real}"\n}\n`,
      "e.toml": `development-team = "${real}"\n`,
      "f.sh": `export APPLE_DEVELOPMENT_TEAM='${real}'\n`,
    });
    expect(assignmentHits(root).sort()).toEqual([
      "a.pbxproj:1",
      "b.pbxproj:1",
      "c.plist:1",
      "d.json:2",
      "e.toml:1",
      "f.sh:1",
    ]);
  });

  it("the assignment check flags every spelling of a real-looking id (positive control)", () => {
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
      "APPLE_DEVELOPMENT_TEAM=XXXXXXXXXX pnpm ios:build",
      'APPLE_DEVELOPMENT_TEAM="$team"',
      "DEVELOPMENT_TEAM = %s;",
    ])
      expect(assignsRealId(line), line).toBe(false);
  });
});
