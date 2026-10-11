import {
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  symlinkSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";
import {
  CHECKOUT,
  E2E_RUNS,
  refuseDataDirInCheckout,
  refuseInCheckout,
} from "./checkout-own";
import { cliEnv, serveFolder, workWrites } from "./e2e/work-writes";

/**
 * A test that starts a Hylla host in this checkout makes the checkout the
 * project it copies files into. The shared helpers refuse such a folder
 * before anything starts; a folder of the test's own passes.
 */
describe("refuseInCheckout", () => {
  const made: string[] = [];
  afterEach(() => {
    for (const dir of made.splice(0))
      rmSync(dir, { recursive: true, force: true });
  });

  function own(prefix: string): string {
    const dir = realpathSync(mkdtempSync(path.join(tmpdir(), prefix)));
    made.push(dir);
    return dir;
  }

  it("names the checkout this app folder is in", () => {
    expect(realpathSync(path.join(CHECKOUT, "app", "package.json"))).toBe(
      path.join(CHECKOUT, "app", "package.json"),
    );
  });

  it("refuses the checkout itself and any folder in it, naming the folder", () => {
    for (const dir of [
      CHECKOUT,
      path.join(CHECKOUT, "app"),
      path.join(CHECKOUT, "app", "test-results", "not-made-yet"),
    ])
      expect(() => refuseInCheckout(dir, "the folder serve starts in")).toThrow(
        new RegExp(
          `the folder serve starts in .*${dir}.* is inside this checkout`,
        ),
      );
  });

  it("refuses a link that leads into the checkout", () => {
    const outside = own("hylla-in-checkout-link-");
    const link = path.join(outside, "app");
    symlinkSync(path.join(CHECKOUT, "app"), link);
    expect(() => refuseInCheckout(link, "the data dir")).toThrow(
      /inside this checkout/,
    );
  });

  it("passes a folder of the test's own outside the checkout", () => {
    const dir = own("hylla-own-");
    mkdirSync(path.join(dir, ".git"));
    expect(() => refuseInCheckout(dir, "the data dir")).not.toThrow();
  });

  it("passes a sibling whose name only starts like the checkout's", () => {
    expect(() =>
      refuseInCheckout(`${CHECKOUT}-sibling`, "the data dir"),
    ).not.toThrow();
  });
});

describe("refuseDataDirInCheckout", () => {
  it("refuses a data dir in the checkout outside the e2e run folders", () => {
    for (const dir of [
      CHECKOUT,
      path.join(CHECKOUT, ".hylla"),
      path.join(CHECKOUT, "app", "hylla-data"),
    ])
      expect(() => refuseDataDirInCheckout(dir, "the data dir")).toThrow(
        new RegExp(`the data dir .*${dir}.* is inside this checkout`),
      );
  });

  it("passes the e2e run's data dir and a folder outside the checkout", () => {
    for (const dir of [
      path.join(E2E_RUNS, "run-1", "hylla-data"),
      path.join(tmpdir(), "hylla-data-not-made"),
      `${CHECKOUT}-sibling`,
    ])
      expect(() => refuseDataDirInCheckout(dir, "the data dir")).not.toThrow();
  });

  it("refuses a sibling of the run folders whose name only starts like it", () => {
    expect(() =>
      refuseDataDirInCheckout(`${E2E_RUNS}-x`, "the data dir"),
    ).toThrow(/inside this checkout/);
  });
});

describe("work-writes' data dir", () => {
  const declared = process.env.HYLLA_WORK_DB;
  afterAll(() => {
    if (declared === undefined) delete process.env.HYLLA_WORK_DB;
    else process.env.HYLLA_WORK_DB = declared;
  });

  it("refuses a work graph in the checkout outside the e2e run folders", () => {
    process.env.HYLLA_WORK_DB = path.join(CHECKOUT, ".hylla", "work.db");
    expect(() => cliEnv()).toThrow(/inside this checkout/);
  });

  it("passes the e2e run's data dir through", () => {
    const data = path.join(E2E_RUNS, "run-1", "hylla-data");
    process.env.HYLLA_WORK_DB = path.join(data, "work.db");
    expect(cliEnv().HYLLA_DATA_DIR).toBe(data);
  });
});

describe("work-writes' serve", () => {
  // The run's open folder, so the folder serve would start in goes with it.
  const open = realpathSync(mkdtempSync(path.join(tmpdir(), "hylla-open-")));
  const declared = process.env.HYLLA_E2E_OPEN_DIR;
  beforeAll(() => {
    process.env.HYLLA_E2E_OPEN_DIR = open;
  });
  afterAll(() => {
    if (declared === undefined) delete process.env.HYLLA_E2E_OPEN_DIR;
    else process.env.HYLLA_E2E_OPEN_DIR = declared;
    rmSync(open, { recursive: true, force: true });
  });

  it("refuses to start serve in this checkout, before it starts", () => {
    expect(() => workWrites([], undefined, path.join(CHECKOUT, "app"))).toThrow(
      /inside this checkout/,
    );
  });

  it("starts serve by default in a folder of its own, outside the checkout", () => {
    const dir = serveFolder();
    expect(path.dirname(dir)).toBe(open);
    expect(() => refuseInCheckout(dir, "serve's folder")).not.toThrow();
    expect(serveFolder()).toBe(dir);
  });
});
