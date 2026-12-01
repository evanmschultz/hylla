// @vitest-environment node
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { afterEach, expect, it, vi } from "vitest";
import {
  PAGE_SERVER_READ_TRIES,
  stopPageServerWatches,
  watchPageServerFailure,
  watchPageServerForRun,
} from "./page-server-watch";

const made: string[] = [];
const watches: { stop: () => void }[] = [];

/** A failure path in an empty folder of the test's own, gone after the test. */
function failurePath(): string {
  const dir = mkdtempSync(path.join(tmpdir(), "hylla-page-watch-"));
  made.push(dir);
  return path.join(dir, "page-server-failure.json");
}

/** Starts a watch that reports and interrupts into spies, never this worker. */
function watch(file: string) {
  const interrupt = vi.fn();
  const report = vi.fn();
  watches.push(
    watchPageServerFailure(file, { interrupt, report, intervalMs: 10 }),
  );
  return { interrupt, report };
}

const tick = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

afterEach(() => {
  for (const w of watches.splice(0)) w.stop();
  for (const dir of made.splice(0))
    rmSync(dir, { recursive: true, force: true });
});

it("interrupts this runner once, naming the cause, when the failure file appears", async () => {
  const file = failurePath();
  const { interrupt, report } = watch(file);
  await tick(50);
  expect(interrupt).not.toHaveBeenCalled();
  writeFileSync(
    file,
    JSON.stringify({ message: "page server aborted: abort: named cause" }),
  );
  await vi.waitFor(() => expect(interrupt).toHaveBeenCalledTimes(1));
  await tick(100);
  expect(interrupt).toHaveBeenCalledTimes(1);
  expect(report).toHaveBeenCalledTimes(1);
  expect(report.mock.calls[0][0]).toContain(
    "page server aborted: abort: named cause",
  );
  expect(report.mock.calls[0][0]).not.toContain("\n");
});

it("refuses to start over a failure file already there, names its cause, and leaves it", () => {
  const file = failurePath();
  writeFileSync(file, JSON.stringify({ message: "an earlier cause" }));
  const interrupt = vi.fn();
  expect(() => watchPageServerFailure(file, { interrupt })).toThrow(file);
  expect(() => watchPageServerFailure(file, { interrupt })).toThrow(
    "an earlier cause",
  );
  expect(existsSync(file)).toBe(true);
  expect(interrupt).not.toHaveBeenCalled();
});

it("refuses a second watch on one file, and takes one again after a stop", async () => {
  const file = failurePath();
  const first = watch(file);
  expect(() => watchPageServerFailure(file, { interrupt: vi.fn() })).toThrow(
    "already watched",
  );
  stopPageServerWatches();
  const second = watch(file);
  writeFileSync(file, JSON.stringify({ message: "the second watch's cause" }));
  await vi.waitFor(() => expect(second.interrupt).toHaveBeenCalledTimes(1));
  expect(first.interrupt).not.toHaveBeenCalled();
});

it("an old watch stopped again leaves a newer watch on its file known and running", async () => {
  const file = failurePath();
  const old = watchPageServerFailure(file, {
    interrupt: vi.fn(),
    intervalMs: 10,
  });
  old.stop();
  const newer = watch(file);
  old.stop();
  expect(() => watchPageServerFailure(file, { interrupt: vi.fn() })).toThrow(
    "already watched",
  );
  stopPageServerWatches();
  writeFileSync(file, JSON.stringify({ message: "late" }));
  await tick(100);
  expect(newer.interrupt).not.toHaveBeenCalled();
});

it("a run's watch ends the one an earlier run left, and its stop ends its own", async () => {
  const file = failurePath();
  const earlier = watch(file);
  // A spy, so a broken stop interrupts nothing but the spy.
  const interrupt = vi.fn();
  const stop = watchPageServerForRun(file, { interrupt, intervalMs: 10 });
  stop();
  writeFileSync(file, JSON.stringify({ message: "late" }));
  await tick(100);
  expect(earlier.interrupt).not.toHaveBeenCalled();
  expect(interrupt).not.toHaveBeenCalled();
  expect(() => watchPageServerForRun(file, { interrupt })).toThrow(file);
});

it("fires nothing after the run's teardown stops every watch", async () => {
  const one = failurePath();
  const two = failurePath();
  const a = watch(one);
  const b = watch(two);
  stopPageServerWatches();
  writeFileSync(one, JSON.stringify({ message: "late" }));
  writeFileSync(two, JSON.stringify({ message: "late" }));
  await tick(100);
  expect(a.interrupt).not.toHaveBeenCalled();
  expect(b.interrupt).not.toHaveBeenCalled();
  expect(a.report).not.toHaveBeenCalled();
});

it.each([
  ["half-written JSON", '{"message": "page server ab'],
  ["JSON with no message", "{}"],
])("still interrupts on %s and says the cause is unreadable", async (_, text) => {
  const file = failurePath();
  const { interrupt, report } = watch(file);
  writeFileSync(file, text);
  await vi.waitFor(() => expect(interrupt).toHaveBeenCalledTimes(1));
  expect(report).toHaveBeenCalledTimes(1);
  expect(report.mock.calls[0][0]).toContain("unreadable");
  expect(report.mock.calls[0][0]).toContain(file);
});

it("takes one failed read for a passing fault, not for the page server's failure", async () => {
  const file = failurePath();
  const interrupt = vi.fn();
  const report = vi.fn();
  let reads = 0;
  const read = vi.fn(() => {
    reads += 1;
    if (reads === 1)
      throw Object.assign(new Error("too many open files"), { code: "EMFILE" });
    return JSON.stringify({ message: "the real cause" });
  });
  watches.push(
    watchPageServerFailure(file, { interrupt, report, intervalMs: 10, read }),
  );
  await vi.waitFor(() => expect(interrupt).toHaveBeenCalledTimes(1));
  expect(report.mock.calls[0][0]).toContain("the real cause");
});

it("takes a file that keeps failing to read as there but unreadable", async () => {
  const file = failurePath();
  const interrupt = vi.fn();
  const report = vi.fn();
  const read = vi.fn((): string => {
    throw Object.assign(new Error("permission denied"), { code: "EACCES" });
  });
  watches.push(
    watchPageServerFailure(file, { interrupt, report, intervalMs: 10, read }),
  );
  await vi.waitFor(() => expect(interrupt).toHaveBeenCalledTimes(1));
  expect(read).toHaveBeenCalledTimes(PAGE_SERVER_READ_TRIES);
  expect(report.mock.calls[0][0]).toContain("unreadable");
});

it("holds no process open: a process running only the watch exits", () => {
  const file = failurePath();
  const module = pathToFileURL(
    path.join(import.meta.dirname, "page-server-watch.ts"),
  ).href;
  const result = spawnSync(
    process.execPath,
    [
      "--input-type=module",
      "-e",
      `import { watchPageServerFailure } from ${JSON.stringify(module)};
watchPageServerFailure(${JSON.stringify(file)}, { interrupt: () => process.exit(7) });`,
    ],
    { encoding: "utf8", timeout: 5_000 },
  );
  expect(result.error, result.stderr).toBeUndefined();
  expect(result.status, result.stderr).toBe(0);
});
