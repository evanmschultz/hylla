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
import { FixtureBoundExpired } from "./fixture-bound";
import { nestedRunFailure, type VitestJsonReport } from "./page-server-report";

/** The nested run's own bound. The test's limit sits above it, so this bound ends a stalled run first. */
const NESTED_RUN_MS = 240_000;

/**
 * The page-server tests leave none of their own folders in the temporary
 * folder once their run ends: run whole in a child whose temporary folder is
 * an empty one of this test's own.
 *
 * Only this suite's own `hylla-page-*` names are judged. The nested
 * Playwright runs keep caches of their own there, which are not this suite's
 * to remove; they are listed in the failure message so a reader sees them.
 *
 * Its suite starts real Node and Playwright programs, so it runs in the
 * `real-programs` vitest project, alone, never in the unit run beside every
 * other worker. A nested test that only ran out of time, or a nested run killed
 * at its bound, fails this test as a bound's expiry, which the gate reruns
 * alone; a failed assertion, a test that did not run or a folder left behind
 * fails it as real.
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
        timeout: NESTED_RUN_MS,
      },
    );
    // A run killed at its bound cannot be judged: vitest writes its JSON
    // report only when the run ends, and its default reporter prints a file's
    // tests only once that file ends, so neither names a failed assertion of
    // this one-file run. It reads as the bound's expiry, which the gate reruns
    // alone; a real failure shows itself in a rerun that ends.
    if ((run.error as NodeJS.ErrnoException | undefined)?.code === "ETIMEDOUT")
      throw new FixtureBoundExpired(
        `the nested page-server.test.ts run passed its ${NESTED_RUN_MS} ms bound and was killed before it wrote a report, so none of its tests could be judged\n${run.stdout}\n${run.stderr}`,
      );
    expect(run.error, run.stderr).toBeUndefined();
    const left = readdirSync(tmp);
    expect(
      left.filter((name) => name.startsWith("hylla-page-")),
      `left in the child's temporary folder: ${JSON.stringify(left)}`,
    ).toEqual([]);
    expect(
      existsSync(reportFile),
      `the child wrote no report; stdout=${JSON.stringify(run.stdout)}; stderr=${JSON.stringify(run.stderr)}`,
    ).toBe(true);
    const report = readFileSync(reportFile, "utf8");
    const failure = nestedRunFailure(
      run.status,
      JSON.parse(report) as VitestJsonReport,
      `report=${report}\n${run.stdout}\n${run.stderr}`,
    );
    if (failure) throw failure;
  } finally {
    rmSync(tmp, { recursive: true, force: true });
    rmSync(reportDir, { recursive: true, force: true });
  }
}, 300_000);
