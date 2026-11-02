// @vitest-environment node
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, expect, it } from "vitest";
import { nestedEnv } from "./nested-runner";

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
      cwd: path.resolve(import.meta.dirname, ".."),
      env: {
        ...env,
        PLAYWRIGHT_JSON_OUTPUT_FILE: report,
        XTASK_E2E_PAGE_SERVER_FAILURE: cause,
        XTASK_E2E_RUNNER_PID: "2147483647",
        PAGE_SERVER_CONTROL: control,
      },
      encoding: "utf8",
      timeout: 30_000,
    },
  );
  expect(result.error, `${result.stdout}\n${result.stderr}`).toBeUndefined();
  return { result, report, cause };
}

it("stops a real Playwright run when its page server exits", () => {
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
});

it.each([
  "exit",
  "spawn-error",
])("records %s even without an abort line and joins the supervisor", (mode) => {
  const dir = ownDir("hylla-page-cause-");
  const cause = path.join(dir, "failure.json");
  const result = spawnSync(
    process.execPath,
    ["tests/fixtures/page-server-exit/owner.mjs", mode, cause],
    {
      cwd: path.resolve(import.meta.dirname, ".."),
      env: nestedEnv(process.env),
      encoding: "utf8",
      timeout: 5_000,
    },
  );
  expect(result.error, result.stderr).toBeUndefined();
  expect(result.status).toBe(1);
  expect(result.stdout).toContain('"result":1');
  expect(result.stdout).toContain("OWNED_RUNNER_INTERRUPTED");
  expect(result.stdout).toContain('"sigtermListeners":0');
  expect(result.stdout).toContain('"sigintListeners":0');
  const failure = JSON.parse(readFileSync(cause, "utf8"));
  expect(failure.message).toContain(
    mode === "exit" ? "exit 23, signal null" : "ENOENT",
  );
  expect(failure.code).toBe(mode === "exit" ? 23 : null);
});

it("keeps the first cause and interrupts once when a child errors and then exits", () => {
  const dir = ownDir("hylla-page-once-");
  const cause = path.join(dir, "failure.json");
  const result = spawnSync(
    process.execPath,
    ["tests/fixtures/page-server-exit/owner.mjs", "error-then-exit", cause],
    {
      cwd: path.resolve(import.meta.dirname, ".."),
      env: nestedEnv(process.env),
      encoding: "utf8",
      timeout: 5_000,
    },
  );
  expect(result.error, result.stderr).toBeUndefined();
  expect(result.status).toBe(1);
  expect(result.stdout.match(/OWNED_RUNNER_INTERRUPTED/g)).toHaveLength(1);
  const failure = JSON.parse(readFileSync(cause, "utf8"));
  expect(failure.message).toBe("page server aborted: first cause");
  expect(failure.code).toBeNull();
});

it.each([
  ["owner-gone", false],
  ["owner-unreachable", true],
])("%s: says so only when the interrupt fails for another reason than the runner having gone", (mode, said) => {
  const dir = ownDir("hylla-page-owner-");
  const result = spawnSync(
    process.execPath,
    [
      "tests/fixtures/page-server-exit/owner.mjs",
      mode as string,
      path.join(dir, "failure.json"),
    ],
    {
      cwd: path.resolve(import.meta.dirname, ".."),
      env: nestedEnv(process.env),
      encoding: "utf8",
      timeout: 5_000,
    },
  );
  expect(result.error, result.stderr).toBeUndefined();
  expect(result.status).toBe(1);
  expect(result.stderr.includes("runner interrupt failed")).toBe(said);
});

it("hands the fast-API flag to the page server's own Node, and the tier's command names it", () => {
  const dir = ownDir("hylla-page-flag-");
  const result = spawnSync(
    process.execPath,
    [
      "tests/fixtures/page-server-exit/owner.mjs",
      "flag",
      path.join(dir, "failure.json"),
    ],
    {
      cwd: path.resolve(import.meta.dirname, ".."),
      env: nestedEnv(process.env),
      encoding: "utf8",
      timeout: 5_000,
    },
  );
  expect(result.error, result.stderr).toBeUndefined();
  expect(result.stdout).toMatch(/CHILD_NODE_FLAGS=.*--no-turbo-fast-api-calls/);
  expect(result.stdout).toMatch(
    /\[page-server\] runs: \S+ --no-turbo-fast-api-calls -e /,
  );
  const config = readFileSync(
    path.resolve(import.meta.dirname, "../playwright.config.ts"),
    "utf8",
  );
  expect(config).toMatch(
    /tests\/page-server\.mjs \$\{JSON\.stringify\(process\.execPath\)\} --no-turbo-fast-api-calls node_modules\/vite\/bin\/vite\.js/,
  );
});

it("still interrupts its owner when saving the cause fails", () => {
  const dir = ownDir("hylla-page-write-");
  const result = spawnSync(
    process.execPath,
    ["tests/fixtures/page-server-exit/owner.mjs", "exit", dir],
    {
      cwd: path.resolve(import.meta.dirname, ".."),
      env: nestedEnv(process.env),
      encoding: "utf8",
      timeout: 5_000,
    },
  );
  expect(result.error, result.stderr).toBeUndefined();
  expect(result.status).toBe(1);
  expect(result.stderr).toContain("could not save server failure");
  expect(result.stdout).toContain("OWNED_RUNNER_INTERRUPTED");
});

it.each([
  "graceful",
  "graceful-int",
])("joins %s without reporting a crash", (mode) => {
  const dir = ownDir("hylla-page-stop-");
  const cause = path.join(dir, "failure.json");
  const result = spawnSync(
    process.execPath,
    ["tests/fixtures/page-server-exit/owner.mjs", mode, cause],
    {
      cwd: path.resolve(import.meta.dirname, ".."),
      env: nestedEnv(process.env),
      encoding: "utf8",
      timeout: 5_000,
    },
  );
  expect(result.error, result.stderr).toBeUndefined();
  expect(result.status).toBe(0);
  expect(result.stdout).toContain('"result":0');
  expect(result.stdout).not.toContain("OWNED_RUNNER_INTERRUPTED");
  expect(result.stdout).toContain('"sigtermListeners":0');
  expect(result.stdout).toContain(
    `"sigintListeners":${mode === "graceful" ? 1 : 0}`,
  );
  expect(existsSync(cause)).toBe(false);
});

it.each([
  "",
  "0",
  "1",
  "-1",
  "1.5",
  "not-a-pid",
])("refuses invalid owner PID %j before launch", (pid) => {
  const result = spawnSync(
    process.execPath,
    ["tests/page-server.mjs", "/not-the-recorded-node"],
    {
      cwd: path.resolve(import.meta.dirname, ".."),
      env: {
        ...nestedEnv(process.env),
        XTASK_E2E_RUNNER_PID: pid,
        XTASK_E2E_PAGE_SERVER_FAILURE: "/not-used",
      },
      encoding: "utf8",
      timeout: 5_000,
    },
  );
  expect(result.status).not.toBe(0);
  expect(result.stderr).toContain(
    "requires its owning runner PID and failure file",
  );
});

it.each([
  ["first-cause", "page server aborted: abort: first cause"],
  ["fatal", "page server aborted: FATAL ERROR: Reached heap limit"],
])("%s: names the first abort line as the cause", (mode, words) => {
  const dir = ownDir("hylla-page-cause-");
  const cause = path.join(dir, "failure.json");
  const result = spawnSync(
    process.execPath,
    ["tests/fixtures/page-server-exit/owner.mjs", mode, cause],
    {
      cwd: path.resolve(import.meta.dirname, ".."),
      env: nestedEnv(process.env),
      encoding: "utf8",
      timeout: 5_000,
    },
  );
  expect(result.error, result.stderr).toBeUndefined();
  expect(result.status).toBe(1);
  expect(JSON.parse(readFileSync(cause, "utf8")).message).toBe(words);
});

it.each([
  "missing-path",
  "wrong-node",
])("refuses %s before starting a child", (mode) => {
  // A pid no process holds: if the refusal ever stopped working, the
  // supervisor would interrupt its owner, and the owner must never be this
  // test runner.
  const env = {
    ...nestedEnv(process.env),
    XTASK_E2E_RUNNER_PID: "2147483647",
  };
  if (mode === "wrong-node")
    Object.assign(env, { XTASK_E2E_PAGE_SERVER_FAILURE: "/not-used" });
  const result = spawnSync(
    process.execPath,
    ["tests/page-server.mjs", "/not-the-recorded-node"],
    {
      cwd: path.resolve(import.meta.dirname, ".."),
      env,
      encoding: "utf8",
      timeout: 5_000,
    },
  );
  expect(result.status).not.toBe(0);
  expect(result.stderr).toContain(
    mode === "wrong-node"
      ? "must use the supervisor's recorded Node executable"
      : "requires its owning runner PID and failure file",
  );
});

it("forwards complete stderr and keeps the final diagnostic bytes after a split abort line", () => {
  const dir = ownDir("hylla-page-tail-");
  const cause = path.join(dir, "failure.json");
  const result = spawnSync(
    process.execPath,
    ["tests/fixtures/page-server-exit/owner.mjs", "diagnostics", cause],
    {
      cwd: path.resolve(import.meta.dirname, ".."),
      env: nestedEnv(process.env),
      encoding: "utf8",
      timeout: 5_000,
    },
  );
  expect(result.error).toBeUndefined();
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

it("does not call normal Playwright teardown a page-server failure", () => {
  const { result, report, cause } = run("healthy");
  expect(result.status, result.stderr).toBe(0);
  expect(existsSync(cause)).toBe(false);
  expect(JSON.parse(readFileSync(report, "utf8")).stats.expected).toBe(2);
});
