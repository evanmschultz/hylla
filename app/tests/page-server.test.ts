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
import { afterEach, expect, it } from "vitest";
import { FixtureBoundExpired } from "./fixture-bound";
import { nestedEnv } from "./nested-runner";

const app = path.resolve(import.meta.dirname, "..");

/**
 * A real Playwright run's own bound. Starting Playwright takes seconds, past
 * vitest's 5 s default, so the two tests that start one take a limit above
 * this bound: a stalled run ends at the bound and says so as a timeout.
 */
const PLAYWRIGHT_RUN_MS = 30_000;
const PLAYWRIGHT_TEST_MS = PLAYWRIGHT_RUN_MS + 10_000;

/** The folders this test made, removed when it ends, passed or failed. */
const made: string[] = [];

/** An empty folder of the test's own, named `prefix…`, gone after the test. */
function ownDir(prefix: string): string {
  const dir = mkdtempSync(path.join(tmpdir(), prefix));
  made.push(dir);
  return dir;
}

afterEach(() => {
  for (const dir of made.splice(0))
    rmSync(dir, { recursive: true, force: true });
});

function run(control: "healthy" | "exit") {
  const dir = ownDir("hylla-page-server-");
  const report = path.join(dir, "report.json");
  const cause = path.join(dir, "failure.json");
  const env = nestedEnv(process.env);
  const result = spawnSync(
    process.execPath,
    [
      "node_modules/@playwright/test/cli.js",
      "test",
      "-c",
      "tests/fixtures/page-server-exit/playwright.config.ts",
    ],
    {
      cwd: app,
      env: {
        ...env,
        PLAYWRIGHT_JSON_OUTPUT_FILE: report,
        XTASK_E2E_PAGE_SERVER_FAILURE: cause,
        PAGE_SERVER_CONTROL: control,
      },
      encoding: "utf8",
      timeout: PLAYWRIGHT_RUN_MS,
    },
  );
  if ((result.error as NodeJS.ErrnoException | undefined)?.code === "ETIMEDOUT")
    throw new FixtureBoundExpired(
      `the ${control} Playwright run passed its ${PLAYWRIGHT_RUN_MS} ms bound\n${result.stdout}\n${result.stderr}`,
    );
  expect(result.error, `${result.stdout}\n${result.stderr}`).toBeUndefined();
  return { result, report, cause };
}

/** The supervisor run in-process by the fixture owner, in `mode`, writing to `failure`. */
function owner(mode: string, failure: string) {
  const result = spawnSync(
    process.execPath,
    ["tests/fixtures/page-server-exit/owner.mjs", mode, failure],
    {
      cwd: app,
      env: nestedEnv(process.env),
      encoding: "utf8",
      timeout: 5_000,
    },
  );
  expect(result.error, result.stderr).toBeUndefined();
  return result;
}

it(
  "stops a real Playwright run when its page server exits",
  () => {
    const { result, report, cause } = run("exit");
    expect(result.status).not.toBe(0);
    const failure = JSON.parse(readFileSync(cause, "utf8"));
    expect(failure.code).toBe(23);
    expect(failure.message).toBe(
      "page server aborted: abort: controlled page-server failure",
    );
    expect(failure.stderr).toContain("diagnostic tail");
    expect(failure.stderr).toMatch(/FINAL_DIAGNOSTIC\n$/);
    expect(result.stderr).toContain("abort: controlled page-server failure");
    // The runner read the file and stopped itself.
    expect(result.stderr).toContain(
      "stopping the run: page server aborted: abort: controlled page-server failure",
    );
    expect(result.stdout).toContain(
      `[page-server] Node ${process.version}: ${process.execPath}`,
    );
    expect(failure.stderrTailBytes).toBe(16_384);
    expect(Buffer.byteLength(failure.stderr)).toBeLessThanOrEqual(16_384);
    expect(failure.runtime).toEqual({
      executable: process.execPath,
      version: process.version,
    });
    const output = readFileSync(report, "utf8");
    expect(output).not.toContain("LATER_SPEC_STARTED_AFTER_PAGE_SERVER_EXIT");
    const later = JSON.parse(output).suites[0].specs[1].tests[0];
    expect(later.results).toEqual([]);
  },
  PLAYWRIGHT_TEST_MS,
);

it.each([
  "exit",
  "spawn-error",
])("records %s even without an abort line, signals no one and joins the supervisor", (mode) => {
  const dir = ownDir("hylla-page-cause-");
  const cause = path.join(dir, "failure.json");
  const result = owner(mode, cause);
  expect(result.status).toBe(1);
  expect(result.stdout).toContain('"result":1');
  expect(result.stdout).toContain('"sigtermListeners":0');
  expect(result.stdout).toContain('"sigintListeners":0');
  expect(result.stderr).not.toContain("runner interrupt failed");
  // Written whole, then renamed into place: no partial file stays beside it.
  expect(readdirSync(dir)).toEqual(["failure.json"]);
  const failure = JSON.parse(readFileSync(cause, "utf8"));
  expect(failure.message).toContain(
    mode === "exit" ? "exit 23, signal null" : "ENOENT",
  );
  expect(failure.code).toBe(mode === "exit" ? 23 : null);
});

it("keeps the first cause when a child errors and then exits", () => {
  const dir = ownDir("hylla-page-once-");
  const cause = path.join(dir, "failure.json");
  const result = owner("error-then-exit", cause);
  expect(result.status).toBe(1);
  const failure = JSON.parse(readFileSync(cause, "utf8"));
  expect(failure.message).toBe("page server aborted: first cause");
  expect(failure.code).toBeNull();
});

it("hands the fast-API flag to the page server's own Node, and the tier's command names it", () => {
  const dir = ownDir("hylla-page-flag-");
  const result = owner("flag", path.join(dir, "failure.json"));
  expect(result.stdout).toMatch(/CHILD_NODE_FLAGS=.*--no-turbo-fast-api-calls/);
  expect(result.stdout).toMatch(
    /\[page-server\] runs: \S+ --no-turbo-fast-api-calls -e /,
  );
  const config = readFileSync(path.join(app, "playwright.config.ts"), "utf8");
  expect(config).toMatch(
    /tests\/page-server\.mjs \$\{JSON\.stringify\(process\.execPath\)\} --no-turbo-fast-api-calls node_modules\/vite\/bin\/vite\.js/,
  );
});

it("says so, exits non-zero and leaves no partial file when saving the cause fails", () => {
  const parent = ownDir("hylla-page-write-");
  const blocked = mkdtempSync(path.join(parent, "failure-"));
  const result = owner("exit", blocked);
  expect(result.status).toBe(1);
  expect(result.stderr).toContain("could not save server failure");
  expect(result.stderr).not.toContain("runner interrupt failed");
  expect(readdirSync(blocked)).toEqual([]);
  expect(readdirSync(parent)).toEqual([path.basename(blocked)]);
});

it("saves the cause when its folder does not exist yet", () => {
  const dir = ownDir("hylla-page-folder-");
  const cause = path.join(dir, "emptied-output", "failure.json");
  const result = owner("exit", cause);
  expect(result.status, result.stderr).toBe(1);
  expect(result.stderr).not.toContain("could not save server failure");
  expect(JSON.parse(readFileSync(cause, "utf8")).message).toContain(
    "page server",
  );
});

it.each([
  "graceful",
  "graceful-int",
])("joins %s without reporting a crash", (mode) => {
  const dir = ownDir("hylla-page-stop-");
  const cause = path.join(dir, "failure.json");
  const result = owner(mode, cause);
  expect(result.status, result.stderr).toBe(0);
  expect(result.stdout).toContain('"result":0');
  expect(result.stdout).toContain('"sigtermListeners":0');
  expect(result.stdout).toContain('"sigintListeners":0');
  expect(existsSync(cause)).toBe(false);
});

it.each([
  ["first-cause", "page server aborted: abort: first cause"],
  ["fatal", "page server aborted: FATAL ERROR: Reached heap limit"],
])("%s: names the first abort line as the cause", (mode, words) => {
  const dir = ownDir("hylla-page-cause-");
  const cause = path.join(dir, "failure.json");
  const result = owner(mode, cause);
  expect(result.status).toBe(1);
  expect(JSON.parse(readFileSync(cause, "utf8")).message).toBe(words);
});

it.each([
  "missing-path",
  "wrong-node",
])("refuses %s before starting a child", (mode) => {
  const env = nestedEnv(process.env);
  if (mode === "wrong-node")
    Object.assign(env, { XTASK_E2E_PAGE_SERVER_FAILURE: "/not-used" });
  const result = spawnSync(
    process.execPath,
    ["tests/page-server.mjs", "/not-the-recorded-node"],
    { cwd: app, env, encoding: "utf8", timeout: 5_000 },
  );
  expect(result.status).not.toBe(0);
  expect(result.stderr).toContain(
    mode === "wrong-node"
      ? "must use the supervisor's recorded Node executable"
      : "page server requires its failure file",
  );
});

it("runs from its failure path alone and leaves the cause there", () => {
  const dir = ownDir("hylla-page-alone-");
  const cause = path.join(dir, "failure.json");
  const result = spawnSync(
    process.execPath,
    ["tests/page-server.mjs", process.execPath, "-e", "process.exit(23)"],
    {
      cwd: app,
      env: { ...nestedEnv(process.env), XTASK_E2E_PAGE_SERVER_FAILURE: cause },
      encoding: "utf8",
      timeout: 5_000,
    },
  );
  expect(result.error, result.stderr).toBeUndefined();
  expect(result.status, result.stderr).toBe(1);
  expect(JSON.parse(readFileSync(cause, "utf8")).code).toBe(23);
});

it("forwards complete stderr and keeps the final diagnostic bytes after a split abort line", () => {
  const dir = ownDir("hylla-page-tail-");
  const cause = path.join(dir, "failure.json");
  const result = owner("diagnostics", cause);
  expect(result.status).toBe(1);
  expect(result.stderr).toContain(
    `PREFIX\nabort: split cause\n${"x".repeat(20000)}FINAL_MARKER\n`,
  );
  expect(result.stderr).toContain(
    "[page-server] page server aborted: abort: split cause",
  );
  const failure = JSON.parse(readFileSync(cause, "utf8"));
  expect(failure.message).toBe("page server aborted: abort: split cause");
  expect(failure.stderr).toBe(`${"x".repeat(16371)}FINAL_MARKER\n`);
});

it(
  "does not call normal Playwright teardown a page-server failure",
  () => {
    const { result, report, cause } = run("healthy");
    expect(result.status, result.stderr).toBe(0);
    expect(existsSync(cause)).toBe(false);
    expect(JSON.parse(readFileSync(report, "utf8")).stats.expected).toBe(2);
  },
  PLAYWRIGHT_TEST_MS,
);
