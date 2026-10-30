import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  OPEN_ROOTS_DIR,
  openRootFor,
  openRootsParentFor,
  prepareOpenRoot,
  sweepRuns,
} from "./e2e-open-root";

const made: string[] = [];

function scratch(): string {
  const dir = mkdtempSync(join(tmpdir(), "hylla-e2e-open-root-test-"));
  made.push(dir);
  return dir;
}

afterEach(() => {
  for (const dir of made.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

/** Run ids in the config's own shape, ordered by the stamp in them. */
function runId(minute: number): string {
  return `run-2026-10-10T09-${String(minute).padStart(2, "0")}-00-000Z`;
}

const RETAIN = 5;
const KEEP_FAILED = 3;

/** What a failed test leaves in its own folder inside a run. */
function leaveEvidence(root: string, run: string, file: string): void {
  mkdirSync(join(root, run, "a-test"), { recursive: true });
  writeFileSync(join(root, run, "a-test", file), "");
}

describe("e2e open folder", () => {
  it.each([
    ["missing", undefined],
    ["malformed", "{bad"],
    ["null", "null"],
    ["incomplete", JSON.stringify({ status: "interrupted", failedTests: [] })],
    ["missing test list", JSON.stringify({ status: "passed" })],
    [
      "failed tests",
      JSON.stringify({ status: "passed", failedTests: ["case"] }),
    ],
  ])("preserves %s result state and reports its evidence path", (_name, state) => {
    const root = scratch();
    const run = join(root, runId(0));
    mkdirSync(run);
    if (state !== undefined) writeFileSync(join(run, ".last-run.json"), state);
    const log = vi.spyOn(console, "info").mockImplementation(() => {});
    try {
      expect(sweepRuns(root, 0, true)).toEqual([]);
      expect(existsSync(run)).toBe(true);
      expect(log).toHaveBeenCalledWith(
        `[hylla-e2e] retained failure or unfinished evidence: ${run}`,
      );
    } finally {
      log.mockRestore();
    }
  });

  it("removes completed green output when none is retained", () => {
    const root = scratch();
    const run = join(root, runId(0));
    mkdirSync(run);
    writeFileSync(
      join(run, ".last-run.json"),
      JSON.stringify({ status: "passed", failedTests: [] }),
    );
    expect(sweepRuns(root, 0, true)).toEqual([runId(0)]);
    expect(existsSync(run)).toBe(false);
  });

  it("keeps failed output after six newer runs while bounding green output", () => {
    const root = scratch();
    for (let minute = 0; minute <= 6; minute += 1) {
      const run = join(root, runId(minute));
      mkdirSync(run);
      writeFileSync(
        join(run, ".last-run.json"),
        JSON.stringify({
          status: minute === 0 ? "failed" : "passed",
          failedTests: minute === 0 ? ["failed-case"] : [],
        }),
      );
    }
    sweepRuns(root, RETAIN, true);
    expect(existsSync(join(root, runId(0)))).toBe(true);
    expect(existsSync(join(root, runId(1)))).toBe(false);
    for (let minute = 2; minute <= 6; minute += 1) {
      expect(existsSync(join(root, runId(minute)))).toBe(true);
    }
  });
  it("another checkout's sweep never deletes a run's open folder", () => {
    const tmp = scratch();
    const laneA = "/repo/lanes/wt-a";
    const laneB = "/repo/lanes/wt-b";

    // Lane A starts first and is still running when lane B starts six runs.
    const older = prepareOpenRoot({
      toplevel: laneA,
      tmp,
      runId: runId(0),
      retain: RETAIN,
    });
    for (let minute = 1; minute <= RETAIN + 1; minute += 1) {
      prepareOpenRoot({
        toplevel: laneB,
        tmp,
        runId: runId(minute),
        retain: RETAIN,
      });
    }

    expect(existsSync(older)).toBe(true);
  });

  it("a checkout still sweeps its own runs down to the retained count", () => {
    const tmp = scratch();
    const lane = "/repo/lanes/wt-a";
    const roots = [];
    for (let minute = 0; minute <= RETAIN + 2; minute += 1) {
      roots.push(
        prepareOpenRoot({
          toplevel: lane,
          tmp,
          runId: runId(minute),
          retain: RETAIN,
        }),
      );
    }

    const kept = roots.filter((root) => existsSync(root));
    expect(kept).toEqual(roots.slice(-RETAIN));
  });

  it("sits in the temporary folder and differs per checkout path, same name included", () => {
    const tmp = scratch();
    const a = openRootsParentFor("/one/wt-x", tmp);
    const b = openRootsParentFor("/two/wt-x", tmp);
    expect(a).not.toBe(b);
    expect(a.startsWith(join(tmp, OPEN_ROOTS_DIR))).toBe(true);
    expect(openRootFor("/one/wt-x", tmp, runId(3))).toBe(join(a, runId(3)));
  });

  it("the shared parent is out of reach of the old bare-tmp sweep's pattern", () => {
    // A checkout without this module deletes `hylla-e2e-open-run-*` in tmp.
    expect(OPEN_ROOTS_DIR.startsWith("hylla-e2e-open-run-")).toBe(false);
  });

  it("a run holding a failed test's trace outlives newer runs, up to its own count", () => {
    const root = scratch();
    for (let minute = 0; minute <= RETAIN + 1; minute += 1) {
      mkdirSync(join(root, runId(minute)));
    }
    leaveEvidence(root, runId(0), "trace.zip");
    expect(sweepRuns(root, RETAIN, KEEP_FAILED)).toEqual([runId(1)]);
    expect(existsSync(join(root, runId(0), "a-test", "trace.zip"))).toBe(true);
  });

  it("a protocol capture alone marks a run as holding a failure", () => {
    const root = scratch();
    for (let minute = 0; minute <= RETAIN; minute += 1) {
      mkdirSync(join(root, runId(minute)));
    }
    leaveEvidence(root, runId(0), "pw-protocol.log");
    expect(sweepRuns(root, RETAIN, KEEP_FAILED)).toEqual([]);
  });

  it("failed runs past their own count go, oldest first", () => {
    const root = scratch();
    for (let minute = 0; minute <= KEEP_FAILED + RETAIN; minute += 1) {
      mkdirSync(join(root, runId(minute)));
      if (minute <= KEEP_FAILED)
        leaveEvidence(root, runId(minute), "trace.zip");
    }
    expect(sweepRuns(root, RETAIN, KEEP_FAILED)).toEqual([runId(0)]);
  });

  it("a run whose tests left other files, or whose evidence sits loose, holds no failure", () => {
    const root = scratch();
    for (let minute = 0; minute <= RETAIN + 1; minute += 1) {
      mkdirSync(join(root, runId(minute)));
    }
    // A passing test's own output, and the run's own report.
    leaveEvidence(root, runId(0), "main-window.png");
    writeFileSync(join(root, runId(0), ".last-run.json"), "{}");
    // Evidence names outside any test's folder.
    writeFileSync(join(root, runId(1), "trace.zip"), "");
    writeFileSync(join(root, runId(1), "pw-protocol.log"), "");
    expect(sweepRuns(root, RETAIN, KEEP_FAILED)).toEqual([runId(0), runId(1)]);
  });

  it("a run entry that is no folder holds no failure and is swept", () => {
    const root = scratch();
    writeFileSync(join(root, runId(0)), "");
    for (let minute = 1; minute <= RETAIN; minute += 1) {
      mkdirSync(join(root, runId(minute)));
    }
    expect(sweepRuns(root, RETAIN, KEEP_FAILED)).toEqual([runId(0)]);
    expect(existsSync(join(root, runId(0)))).toBe(false);
  });

  it("with no failed-run count a failed run is swept like any other", () => {
    const root = scratch();
    for (let minute = 0; minute <= RETAIN; minute += 1) {
      mkdirSync(join(root, runId(minute)));
    }
    leaveEvidence(root, runId(0), "trace.zip");
    expect(sweepRuns(root, RETAIN)).toEqual([runId(0)]);
  });

  it("the sweep leaves entries that are not run directories", () => {
    const root = scratch();
    mkdirSync(join(root, "keep-me"));
    for (let minute = 0; minute <= RETAIN; minute += 1) {
      mkdirSync(join(root, runId(minute)));
    }
    expect(sweepRuns(root, RETAIN)).toEqual([runId(0)]);
    expect(existsSync(join(root, "keep-me"))).toBe(true);
  });
});
