// @vitest-environment node
import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, it } from "vitest";

/** The parts of vitest's JSON report this check reads. */
type VitestJsonReport = {
  success?: boolean;
  numTotalTests?: number;
  numPassedTests?: number;
  testResults?: {
    name?: string;
    assertionResults?: { status?: string }[];
  }[];
};

/**
 * Every test of page-server.test.ts ran and passed, read from the run's JSON
 * report rather than from a fixed count: a filtered, skipped or empty run
 * proves nothing.
 */
function everyPageServerTestPassed(report: VitestJsonReport): boolean {
  const files = report.testResults ?? [];
  if (files.length !== 1) return false;
  const [only] = files;
  if (!only.name?.endsWith("/tests/page-server.test.ts")) return false;
  const statuses = (only.assertionResults ?? []).map((test) => test.status);
  return (
    report.success === true &&
    statuses.length > 0 &&
    report.numTotalTests === statuses.length &&
    report.numPassedTests === statuses.length &&
    statuses.every((status) => status === "passed")
  );
}

const FILE = "/app/tests/page-server.test.ts";
const passed = { status: "passed" };

it.each<{ name: string; report: VitestJsonReport; accepted: boolean }>([
  {
    name: "every test passed",
    report: {
      success: true,
      numTotalTests: 2,
      numPassedTests: 2,
      testResults: [{ name: FILE, assertionResults: [passed, passed] }],
    },
    accepted: true,
  },
  { name: "empty report", report: {}, accepted: false },
  {
    name: "no tests",
    report: {
      success: true,
      numTotalTests: 0,
      numPassedTests: 0,
      testResults: [{ name: FILE, assertionResults: [] }],
    },
    accepted: false,
  },
  {
    name: "one failed",
    report: {
      success: false,
      numTotalTests: 2,
      numPassedTests: 1,
      testResults: [
        { name: FILE, assertionResults: [passed, { status: "failed" }] },
      ],
    },
    accepted: false,
  },
  {
    name: "one skipped by a filter",
    report: {
      success: true,
      numTotalTests: 2,
      numPassedTests: 1,
      testResults: [
        { name: FILE, assertionResults: [passed, { status: "skipped" }] },
      ],
    },
    accepted: false,
  },
  {
    name: "counts that disagree with the tests",
    report: {
      success: true,
      numTotalTests: 3,
      numPassedTests: 3,
      testResults: [{ name: FILE, assertionResults: [passed, passed] }],
    },
    accepted: false,
  },
  {
    name: "another file",
    report: {
      success: true,
      numTotalTests: 1,
      numPassedTests: 1,
      testResults: [
        {
          name: "/app/tests/page-server-watch.test.ts",
          assertionResults: [passed],
        },
      ],
    },
    accepted: false,
  },
  {
    name: "a second file beside it",
    report: {
      success: true,
      numTotalTests: 2,
      numPassedTests: 2,
      testResults: [
        { name: FILE, assertionResults: [passed] },
        {
          name: "/app/tests/nested-runner.test.ts",
          assertionResults: [passed],
        },
      ],
    },
    accepted: false,
  },
])("page-server report predicate: $name", ({ report, accepted }) => {
  expect(everyPageServerTestPassed(report)).toBe(accepted);
});

/**
 * The page-server tests leave none of their own folders in the temporary
 * folder once their run ends: run whole in a child whose temporary folder is
 * an empty one of this test's own.
 *
 * Only this suite's own `hylla-page-*` names are judged. The nested
 * Playwright runs keep caches of their own there, which are not this suite's
 * to remove; they are listed in the failure message so a reader sees them.
 */
it("page-server.test.ts leaves no hylla-page-* folder behind", () => {
  const tmp = mkdtempSync(path.join(tmpdir(), "page-server-leak-probe-"));
  // The report sits outside the child's temporary folder, which is judged.
  const reportDir = mkdtempSync(path.join(tmpdir(), "page-server-report-"));
  const reportFile = path.join(reportDir, "report.json");
  try {
    const run = spawnSync(
      path.join("node_modules", ".bin", "vitest"),
      [
        "run",
        "--config",
        "tests/page-server.vitest.config.ts",
        "tests/page-server.test.ts",
        "--reporter=default",
        "--reporter=json",
        `--outputFile.json=${reportFile}`,
      ],
      {
        cwd: path.resolve(import.meta.dirname, ".."),
        env: { ...process.env, TMPDIR: tmp },
        encoding: "utf8",
        timeout: 240_000,
      },
    );
    expect(run.error, run.stderr).toBeUndefined();
    expect(run.status, `${run.stdout}\n${run.stderr}`).toBe(0);
    // Every test of the file ran: a filtered or empty run proves nothing.
    expect(
      existsSync(reportFile),
      `the child wrote no report; stdout=${JSON.stringify(run.stdout)}; stderr=${JSON.stringify(run.stderr)}`,
    ).toBe(true);
    const report = readFileSync(reportFile, "utf8");
    expect(
      everyPageServerTestPassed(JSON.parse(report) as VitestJsonReport),
      `report=${report}; stdout=${JSON.stringify(run.stdout)}`,
    ).toBe(true);
    const left = readdirSync(tmp);
    expect(
      left.filter((name) => name.startsWith("hylla-page-")),
      `left in the child's temporary folder: ${JSON.stringify(left)}`,
    ).toEqual([]);
  } finally {
    rmSync(tmp, { recursive: true, force: true });
    rmSync(reportDir, { recursive: true, force: true });
  }
}, 300_000);
