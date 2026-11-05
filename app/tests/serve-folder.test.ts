import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { serveFolder } from "./e2e/work-writes";
import { releaseServeFolder, takeServeFolder } from "./serve-folder";

/**
 * The serve folder in this process: where it is taken, that it is taken once,
 * and that its release removes it whole. Its removal when a vitest file ends
 * is proven in a child process (`serve-folder-owned.test.ts`).
 */

const OPEN = "HYLLA_E2E_OPEN_DIR";
let saved: string | undefined;
let open: string;

beforeEach(() => {
  saved = process.env[OPEN];
  open = realpathSync(mkdtempSync(path.join(tmpdir(), "serve-folder-open-")));
});

afterEach(() => {
  releaseServeFolder();
  if (saved === undefined) delete process.env[OPEN];
  else process.env[OPEN] = saved;
  rmSync(open, { recursive: true, force: true });
});

describe("takeServeFolder", () => {
  it("sits in the run's open folder when one is named", () => {
    process.env[OPEN] = open;
    const folder = takeServeFolder();
    expect(path.dirname(folder)).toBe(open);
    expect(path.basename(folder)).toMatch(/^hylla-serve-/);
    expect(readdirSync(folder)).toEqual([]);
  });

  it("sits in the system's temporary folder when none is named, or it is empty", () => {
    for (const named of [undefined, ""]) {
      if (named === undefined) delete process.env[OPEN];
      else process.env[OPEN] = named;
      const folder = takeServeFolder();
      expect(path.dirname(folder)).toBe(realpathSync(tmpdir()));
      releaseServeFolder();
    }
  });

  it("is taken once per process, and again only after its release", () => {
    process.env[OPEN] = open;
    const first = takeServeFolder();
    expect(takeServeFolder()).toBe(first);
    releaseServeFolder();
    const second = takeServeFolder();
    expect(second).not.toBe(first);
    expect(existsSync(second)).toBe(true);
  });
});

describe("releaseServeFolder", () => {
  it("removes the folder with everything in it", () => {
    process.env[OPEN] = open;
    const folder = takeServeFolder();
    mkdirSync(path.join(folder, "inside"));
    writeFileSync(path.join(folder, "inside", "file"), "x");
    releaseServeFolder();
    expect(existsSync(folder)).toBe(false);
    expect(readdirSync(open)).toEqual([]);
  });

  it("does nothing when no folder was taken", () => {
    expect(() => releaseServeFolder()).not.toThrow();
  });

  it("does not fail when the folder is already gone", () => {
    process.env[OPEN] = open;
    rmSync(takeServeFolder(), { recursive: true });
    expect(() => releaseServeFolder()).not.toThrow();
  });
});

describe("serveFolder", () => {
  it("refuses a folder inside this checkout", () => {
    // An ignored folder of the checkout's own, removed after.
    const results = path.resolve(import.meta.dirname, "..", "test-results");
    mkdirSync(results, { recursive: true });
    const inside = mkdtempSync(path.join(results, "serve-folder-inside-"));
    process.env[OPEN] = inside;
    try {
      expect(() => serveFolder()).toThrow(/inside this checkout/);
    } finally {
      releaseServeFolder();
      rmSync(inside, { recursive: true, force: true });
    }
  });

  it("gives the taken folder when it is outside the checkout", () => {
    process.env[OPEN] = open;
    expect(serveFolder()).toBe(takeServeFolder());
  });
});
