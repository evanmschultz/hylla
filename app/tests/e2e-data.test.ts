import { mkdtempSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, it } from "vitest";
import { E2E_RUNS } from "./checkout-own";
import { backendEnv, runRoot, setRunData } from "./e2e-data";
import { fixtureOutputDir } from "./playwright-output";

it("replaces the shell data folder before helpers, servers and seeders start", () => {
  const root = runRoot("run-example");
  const dir = `${E2E_RUNS}/run-example/hylla-data`;
  const env = {
    HYLLA_DATA_DIR: "/imaginary/other",
    HYLLA_SETTINGS_DB: "/imaginary/other/settings.db",
    HYLLA_WORK_DB: "/imaginary/other/work.db",
  };
  const parent = { ...env, HYLLA_E2E_RUN_ID: "run-example" };
  const overrides = setRunData(env, root, dir);
  const expected = {
    HYLLA_DATA_DIR: dir,
    HYLLA_SETTINGS_DB: `${dir}/settings.db`,
    HYLLA_WORK_DB: `${dir}/work.db`,
  };
  expect(env).toEqual(expected);
  expect(overrides).toEqual(expected);
  expect(backendEnv(dir, parent)).toMatchObject(expected);
  expect(backendEnv(`${root}/private`, parent)).toMatchObject({
    HYLLA_DATA_DIR: `${root}/private`,
    HYLLA_SETTINGS_DB: `${root}/private/settings.db`,
    HYLLA_WORK_DB: `${root}/private/work.db`,
  });
  expect(parent.HYLLA_DATA_DIR).toBe("/imaginary/other");
});

it("refuses an escaped run or data folder before changing the environment", () => {
  const root = runRoot("run-example");
  const env = { HYLLA_DATA_DIR: "/imaginary/other" };
  for (const dir of [
    root,
    `${root}-other/data`,
    `${root}/../other`,
    "/imaginary/other",
  ]) {
    expect(() => setRunData(env, root, dir)).toThrow(
      /inside the run's temporary folder/,
    );
    expect(env).toEqual({ HYLLA_DATA_DIR: "/imaginary/other" });
  }
  expect(() => runRoot("../other")).toThrow(/run id/);
});

it("refuses an empty run id instead of using the shared results folder", () => {
  expect(() => runRoot("")).toThrow(/run id/);
});

it("refuses a symlinked data folder even when the target is missing", () => {
  const root = mkdtempSync(join(tmpdir(), "hylla-data-link-"));
  try {
    const dir = join(root, "hylla-data");
    symlinkSync("../imaginary-missing-folder", dir, "dir");
    const env = {};
    expect(() => setRunData(env, root, dir)).toThrow(/not a link/);
    expect(env).toEqual({});
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

it("keeps each warm probe below an inherited run instead of emptying it", () => {
  const original = process.env;
  try {
    process.env = { ...original, HYLLA_E2E_RUN_ID: "run-example" };
    for (const probe of ["warm-controls", "warm-expiry"] as const) {
      const output = fixtureOutputDir(probe);
      expect(output).toBe(`${E2E_RUNS}/run-example/${probe}`);
      expect(process.env.HYLLA_DATA_DIR).toBe(output);
    }
  } finally {
    process.env = original;
  }
});
