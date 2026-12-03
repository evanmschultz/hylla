import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  claimRun,
  OPEN_ROOTS_DIR,
  OWNER_SUFFIX,
  openRootFor,
  openRootsParentFor,
  ownerAlive,
  type ProbePid,
  prepareOpenRoot,
  type RunEntry,
  runsToRemove,
  sweepRuns,
  UNREADABLE_OWNER_MAX_AGE_MS,
} from "./e2e-open-root";

const made: string[] = [];
function scratch(): string {
  const dir = mkdtempSync(join(tmpdir(), "hylla-e2e-open-root-test-"));
  made.push(dir);
  return dir;
}
afterEach(() => {
  vi.restoreAllMocks();
  for (const dir of made.splice(0))
    rmSync(dir, { recursive: true, force: true });
});
function runId(minute: number): string {
  return `run-2026-10-10T09-${String(minute).padStart(2, "0")}-00-000Z`;
}
const GREEN = JSON.stringify({ status: "passed", failedTests: [] });
function run(root: string, minute: number, state: string | undefined): string {
  const dir = join(root, runId(minute));
  mkdirSync(dir);
  if (state !== undefined) writeFileSync(join(dir, ".last-run.json"), state);
  return dir;
}
/** A pid the fake probe calls gone. */
const DEAD_PID = 2 ** 30;
function errno(code: string): NodeJS.ErrnoException {
  return Object.assign(new Error(code), { code });
}
/** Only this test process lives; sends no signal. */
const probe: ProbePid = (pid) => {
  if (pid !== process.pid) throw errno("ESRCH");
};

describe("runsToRemove", () => {
  const g = (minute: number): RunEntry => ({
    name: runId(minute),
    green: true,
    live: false,
  });
  const f = (minute: number): RunEntry => ({
    name: runId(minute),
    green: false,
    live: false,
  });
  const live = (minute: number): RunEntry => ({
    name: runId(minute),
    green: false,
    live: true,
  });
  const cases: [string, RunEntry[], number, number, number[]][] = [
    ["nothing to bound", [g(0), g(1)], 3, 3, []],
    ["keeps the newest of green runs", [g(0), g(1), g(2), g(3)], 2, 0, [0, 1]],
    ["order of input does not matter", [g(3), g(0), g(2), g(1)], 2, 0, [0, 1]],
    [
      "keeps older failures in their own band",
      [f(0), f(1), g(2), f(3), g(4), g(5)],
      2,
      2,
      [0, 2],
    ],
    [
      "a failure in the newest band uses no failure slot",
      [f(0), f(1), f(2)],
      1,
      1,
      [0],
    ],
    ["zero bounds remove every run", [f(0), g(1)], 0, 0, [0, 1]],
    ["a live run is never removed", [live(0), g(1), g(2)], 1, 0, [1]],
    [
      "names outside the run pattern are never removed",
      [
        { name: "pinned-bins", green: true, live: false },
        { name: "run-retention-red", green: true, live: false },
        g(0),
      ],
      0,
      0,
      [0],
    ],
  ];
  for (const [name, runs, retain, retainFailed, want] of cases)
    it(name, () => {
      expect(runsToRemove(runs, retain, retainFailed)).toEqual(want.map(runId));
    });

  it("sorts a fixture run by its time stamp", () => {
    const fixture = `${runId(5)}-warm-controls-ca90ffd6-daac-416f-8ed0-67b24cc426a2`;
    expect(
      runsToRemove(
        [g(4), { name: fixture, green: true, live: false }, g(6)],
        2,
        0,
      ),
    ).toEqual([runId(4)]);
  });

  for (const value of [
    -1,
    0.5,
    Number.NaN,
    Number.POSITIVE_INFINITY,
    Number.MAX_SAFE_INTEGER + 1,
  ])
    it(`refuses the bound ${value}`, () => {
      expect(() => runsToRemove([], value, 0)).toThrow(/retain must/);
      expect(() => runsToRemove([], 0, value)).toThrow(/retainFailed must/);
    });
});

describe("sweepRuns", () => {
  it("bounds failed and unfinished runs as well as green ones", () => {
    const root = scratch();
    vi.spyOn(console, "info").mockImplementation(() => {});
    const states: [string, string | undefined][] = [
      ["missing", undefined],
      ["malformed", "{bad"],
      ["null", "null"],
      [
        "unfinished",
        JSON.stringify({ status: "interrupted", failedTests: [] }),
      ],
      ["failed", JSON.stringify({ status: "failed", failedTests: ["case"] })],
      ["missing test list", JSON.stringify({ status: "passed" })],
      [
        "contradictory test list",
        JSON.stringify({ status: "passed", failedTests: ["case"] }),
      ],
    ];
    states.forEach(([, state], minute) => {
      run(root, minute, state);
    });
    run(root, 7, GREEN);
    run(root, 8, GREEN);
    // Newest two kept; of the older non-green ones, the newest three kept.
    expect(sweepRuns(root, 2, 3, [], probe)).toEqual([0, 1, 2, 3].map(runId));
    for (let minute = 4; minute <= 8; minute++)
      expect(existsSync(join(root, runId(minute)))).toBe(true);
  });

  for (const file of ["trace.zip", "pw-protocol.log"])
    it(`counts green metadata with ${file} as a failure`, () => {
      const root = scratch();
      vi.spyOn(console, "info").mockImplementation(() => {});
      const evidence = run(root, 0, GREEN);
      mkdirSync(join(evidence, "a-test"));
      writeFileSync(join(evidence, "a-test", file), "failure bytes");
      run(root, 1, GREEN);
      run(root, 2, GREEN);
      expect(sweepRuns(root, 1, 1, [], probe)).toEqual([runId(1)]);
      expect(existsSync(join(evidence, "a-test", file))).toBe(true);
    });

  it("rejects an invalid bound before any deletion", () => {
    const root = scratch();
    const green = run(root, 0, GREEN);
    expect(() => sweepRuns(root, 0, -1)).toThrow(/retainFailed/);
    expect(() => sweepRuns(root, -1)).toThrow(/retain/);
    expect(existsSync(green)).toBe(true);
  });

  it("leaves files, symlinks and other names", () => {
    const root = scratch();
    const outside = scratch();
    const target = run(outside, 9, GREEN);
    writeFileSync(join(root, runId(0)), "not a run directory");
    symlinkSync(target, join(root, runId(2)));
    mkdirSync(join(root, "keep-me"));
    mkdirSync(join(root, "run-retention-red"));
    run(root, 1, GREEN);
    expect(sweepRuns(root, 0, 0, [], probe)).toEqual([runId(1)]);
    for (const name of [runId(0), runId(2), "keep-me", "run-retention-red"])
      expect(existsSync(join(root, name))).toBe(true);
    expect(existsSync(target)).toBe(true);
  });

  it("never removes a run whose runner lives", () => {
    const root = scratch();
    const mine = run(root, 0, undefined);
    claimRun(root, runId(0));
    run(root, 1, undefined);
    writeFileSync(join(root, `${runId(1)}${OWNER_SUFFIX}`), String(DEAD_PID));
    expect(sweepRuns(root, 0, 0, [], probe)).toEqual([runId(1)]);
    expect(existsSync(mine)).toBe(true);
    expect(existsSync(join(root, `${runId(0)}${OWNER_SUFFIX}`))).toBe(true);
    expect(existsSync(join(root, `${runId(1)}${OWNER_SUFFIX}`))).toBe(false);
  });

  it("removes a removed run's companions and orphans, keeps the kept and live", () => {
    const root = scratch();
    const bins = scratch();
    for (let minute = 0; minute <= 3; minute++)
      mkdirSync(join(bins, runId(minute)));
    run(root, 1, GREEN);
    run(root, 2, GREEN);
    claimRun(root, runId(3));
    mkdirSync(join(bins, "not-a-run"));
    // 0: orphan, 1: swept, 2: kept, 3: live with no run folder yet.
    expect(sweepRuns(root, 1, 0, [bins], probe)).toEqual([runId(1)]);
    expect(existsSync(join(bins, runId(0)))).toBe(false);
    expect(existsSync(join(bins, runId(1)))).toBe(false);
    expect(existsSync(join(bins, runId(2)))).toBe(true);
    expect(existsSync(join(bins, runId(3)))).toBe(true);
    expect(existsSync(join(bins, "not-a-run"))).toBe(true);
  });
});

describe("ownerAlive", () => {
  const OLD = UNREADABLE_OWNER_MAX_AGE_MS + 60_000;
  // marker: its text, "dir" for one that cannot be read, undefined for none.
  // answer: what the probe does; "ok" answers, a code is thrown.
  const cases: [
    string,
    string | "dir" | undefined,
    string,
    number,
    boolean,
    number | undefined,
  ][] = [
    ["no marker: no runner claimed it", undefined, "ok", 0, false, undefined],
    ["the probe answers", "4242", "ok", 0, true, 4242],
    ["ESRCH: the runner is gone", "4242", "ESRCH", 0, false, 4242],
    ["EPERM: it lives under another user", "4242", "EPERM", 0, true, 4242],
    ["an unknown errno keeps the run", "4242", "EINVAL", 0, true, 4242],
    ["a pid with spaces round it", " 4242\n", "ok", 0, true, 4242],
    ["pid 0 is a group: kept while young", "0", "ok", 0, true, undefined],
    ["pid 0 is a group: dead once old", "0", "ok", OLD, false, undefined],
    ["a negative pid: kept while young", "-5", "ok", 0, true, undefined],
    ["a negative pid: dead once old", "-5", "ok", OLD, false, undefined],
    ["pid 1: kept while young", "1", "ok", 0, true, undefined],
    ["pid 1: dead once old", "1", "ok", OLD, false, undefined],
    ["an empty marker: kept while young", "", "ok", 0, true, undefined],
    ["an empty marker: dead once old", "", "ok", OLD, false, undefined],
    ["garbage: kept while young", "abc", "ok", 0, true, undefined],
    ["garbage: dead once old", "abc", "ok", OLD, false, undefined],
    ["a pid with a tail", "12abc", "ok", 0, true, undefined],
    ["hex is not a pid", "0x10", "ok", OLD, false, undefined],
    ["an exponent is not a pid", "1e3", "ok", OLD, false, undefined],
    ["a fraction is not a pid", "12.5", "ok", OLD, false, undefined],
    ["past int32 is not a pid", "4294967296", "ok", OLD, false, undefined],
    ["an unreadable marker: kept while young", "dir", "ok", 0, true, undefined],
    ["an unreadable marker: dead once old", "dir", "ok", OLD, false, undefined],
  ];
  for (const [name, marker, answer, age, want, probed] of cases)
    it(name, () => {
      const root = scratch();
      const path = join(root, `${runId(0)}${OWNER_SUFFIX}`);
      if (marker === "dir") mkdirSync(path);
      else if (marker !== undefined) writeFileSync(path, marker);
      const asked: number[] = [];
      const fake: ProbePid = (pid) => {
        asked.push(pid);
        if (answer !== "ok") throw errno(answer);
      };
      expect(ownerAlive(root, runId(0), fake, Date.now() + age)).toBe(want);
      expect(asked).toEqual(probed === undefined ? [] : [probed]);
    });
});

describe("e2e open folder", () => {
  it("one checkout's sweep never reaches another checkout's open folders", () => {
    const tmp = scratch();
    const runs = scratch();
    const other = prepareOpenRoot({
      toplevel: "/repo/lanes/wt-a",
      tmp,
      runId: runId(0),
    });
    const stale = prepareOpenRoot({
      toplevel: "/repo/lanes/wt-b",
      tmp,
      runId: runId(1),
    });
    sweepRuns(runs, 0, 0, [openRootsParentFor("/repo/lanes/wt-b", tmp)], probe);
    expect(existsSync(other)).toBe(true);
    expect(existsSync(stale)).toBe(false);
  });

  it("uses distinct checkout parents outside the old sweep pattern", () => {
    const tmp = scratch();
    const a = openRootsParentFor("/one/wt-x", tmp);
    expect(a).not.toBe(openRootsParentFor("/two/wt-x", tmp));
    expect(a.startsWith(join(tmp, OPEN_ROOTS_DIR))).toBe(true);
    expect(openRootFor("/one/wt-x", tmp, runId(3))).toBe(join(a, runId(3)));
    expect(OPEN_ROOTS_DIR.startsWith("hylla-e2e-open-run-")).toBe(false);
  });
});
