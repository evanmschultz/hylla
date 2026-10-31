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

describe("e2e open folder", () => {
  it.each([
    ["missing", undefined],
    ["malformed", "{bad"],
    ["null", "null"],
    ["unfinished", JSON.stringify({ status: "interrupted", failedTests: [] })],
    ["failed", JSON.stringify({ status: "failed", failedTests: ["case"] })],
    ["missing test list", JSON.stringify({ status: "passed" })],
    [
      "contradictory test list",
      JSON.stringify({ status: "passed", failedTests: ["case"] }),
    ],
  ])("preserves %s with a numeric zero failure bound", (_name, state) => {
    const root = scratch();
    const evidence = run(root, 0, state);
    const green = run(root, 1, GREEN);
    const log = vi.spyOn(console, "info").mockImplementation(() => {});
    expect(sweepRuns(root, 0, 0)).toEqual([runId(1)]);
    expect(existsSync(evidence)).toBe(true);
    expect(existsSync(green)).toBe(false);
    expect(log).toHaveBeenCalledWith(
      `[hylla-e2e] retained failure or unfinished evidence: ${evidence}`,
    );
  });

  it.each([
    "trace.zip",
    "pw-protocol.log",
  ])("preserves contradictory green metadata with %s", (file) => {
    const root = scratch();
    const evidence = run(root, 0, GREEN);
    mkdirSync(join(evidence, "a-test"));
    writeFileSync(join(evidence, "a-test", file), "failure bytes");
    run(root, 1, GREEN);
    expect(sweepRuns(root, 0, 0)).toEqual([runId(1)]);
    expect(existsSync(join(evidence, "a-test", file))).toBe(true);
  });

  it("preserves an unreadable result with a green accepted control", () => {
    const root = scratch();
    const evidence = run(root, 0, undefined);
    mkdirSync(join(evidence, ".last-run.json"));
    run(root, 1, GREEN);
    expect(sweepRuns(root, 0)).toEqual([runId(1)]);
    expect(existsSync(evidence)).toBe(true);
  });

  it.each([
    true,
    false,
    "0",
    null,
    -1,
    0.5,
    NaN,
    Infinity,
    Number.MAX_SAFE_INTEGER + 1,
  ])("rejects invalid failure bound %s before any deletion", (value) => {
    const root = scratch();
    const green = run(root, 0, GREEN);
    expect(() => sweepRuns(root, 0, value as number)).toThrow(/retainFailed/);
    expect(existsSync(green)).toBe(true);
  });
  it.each([
    true,
    "0",
    null,
    -1,
    0.5,
    NaN,
    Infinity,
    Number.MAX_SAFE_INTEGER + 1,
  ])("rejects invalid green bound %s before any deletion", (value) => {
    const root = scratch();
    const green = run(root, 0, GREEN);
    expect(() => sweepRuns(root, value as number)).toThrow(/retain/);
    expect(existsSync(green)).toBe(true);
  });

  it.each([
    0, 1, 5, 6, 7,
  ])("bounds only proven-green candidates at %s", (retain) => {
    const root = scratch();
    const unfinished = run(root, 0, undefined);
    for (let minute = 1; minute <= 6; minute++) run(root, minute, GREEN);
    expect(sweepRuns(root, retain, 0)).toEqual(
      Array.from({ length: Math.max(0, 6 - retain) }, (_, i) => runId(i + 1)),
    );
    expect(existsSync(unfinished)).toBe(true);
    for (let minute = 1; minute <= 6; minute++)
      expect(existsSync(join(root, runId(minute)))).toBe(minute > 6 - retain);
  });

  it("without a green bound deletes nothing", () => {
    const root = scratch();
    const green = run(root, 0, GREEN);
    expect(sweepRuns(root, undefined, 0)).toEqual([]);
    expect(existsSync(green)).toBe(true);
  });

  it("without a green bound does not inspect a missing root", () => {
    const root = join(scratch(), "not-created");
    expect(sweepRuns(root, undefined, 0)).toEqual([]);
    expect(existsSync(root)).toBe(false);
  });

  it("leaves non-directories and unrelated entries", () => {
    const root = scratch();
    writeFileSync(join(root, runId(0)), "not a run directory");
    mkdirSync(join(root, "keep-me"));
    run(root, 1, GREEN);
    expect(sweepRuns(root, 0)).toEqual([runId(1)]);
    expect(existsSync(join(root, runId(0)))).toBe(true);
    expect(existsSync(join(root, "keep-me"))).toBe(true);
  });

  it("preserves both checkouts' unfinished open folders", () => {
    const tmp = scratch();
    const older = prepareOpenRoot({
      toplevel: "/repo/lanes/wt-a",
      tmp,
      runId: runId(0),
      retain: 0,
    });
    for (let minute = 1; minute <= 7; minute++)
      prepareOpenRoot({
        toplevel: "/repo/lanes/wt-b",
        tmp,
        runId: runId(minute),
        retain: 0,
      });
    expect(existsSync(older)).toBe(true);
    expect(existsSync(openRootFor("/repo/lanes/wt-b", tmp, runId(1)))).toBe(
      true,
    );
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
